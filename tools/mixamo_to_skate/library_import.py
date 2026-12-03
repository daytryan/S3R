"""Game-facing import job. File chooser and CPU thumbnail run outside the game."""
import hashlib
import json
import os
import shutil
import tempfile
from datetime import datetime, timezone
from pathlib import Path

import numpy as np
from PIL import Image

from converter import REQUIRED, convert_file, sha, validate_output
from glb import ConversionError, Document, Writer, require
from simplify import simplify

# The game sends imports online compressed and refuses past 8 MiB (appearance.rs MAX_ONLINE); zlib level 6 is a
# conservative stand-in for its zstd here, so "too big online" is only ever said early, never wrongly withheld.
MAX_ONLINE = 8*1024*1024
ONLINE_TEXTURE = 1024
# What other players' games accept (appearance.rs validate_glb, 11-07): texture pixels (once per texture), accessor
# elements (per use), primitives, and the GLB unpacked.
ONLINE_PIXELS = 8*1024*1024
ONLINE_ELEMENTS = 2*1024*1024
ONLINE_PRIMITIVES = 64
ONLINE_IMAGES = 32
ONLINE_TEXTURES = 64
ONLINE_UNPACKED = 32*1024*1024
# Material maps the online copy keeps, most first: past ONLINE_IMAGES or ONLINE_TEXTURES, occlusion, emission, metal and
# normal maps go (in that order) before any base colour.
MAP_SLOTS = (None,
             {'baseColorTexture', 'normalTexture', 'metallicRoughnessTexture', 'emissiveTexture'},
             {'baseColorTexture', 'normalTexture', 'metallicRoughnessTexture'},
             {'baseColorTexture', 'normalTexture'},
             {'baseColorTexture'})
# User 11-07 ("unlimited vertices but small models"): at most this many of your triangles are drawn for others
# (VRChat's PC "Very Poor" line); you keep every one.
ONLINE_TRIANGLES = 70_000
# Copies made before these limits are made again (refresh_online).
ONLINE_VERSION = 2
MESSAGES = {
    'no-skeleton':'This model has no skeleton. Rig it on Mixamo or AccuRIG first, then import it again.',
    'missing-bones':"This model's skeleton is missing arms, legs or a head, so it can't skate.",
    'unsupported-file':'Only FBX, GLB, glTF and VRM models can be imported.',
    'too-big':'This model is too big to import.',
    'broken-file':"This model file couldn't be read.",
    'unsupported-model':"This model can't be used as a skater.",
}


def online_copy(character, output):
    """What other players download: character.glb as their game accepts it (appearance.rs validate_glb). Images no
    material uses go, primitives of one material become one, textures are at most ONLINE_TEXTURE px, and a model past
    ONLINE_TRIANGLES or the limits gets fewer triangles (yours stay as they are), then smaller textures. Returns
    whether it fits online; the last copy tried is written either way."""
    doc, output = Document(character), Path(output)
    parts = _parts(doc)
    body = [i for i, part in enumerate(parts) if not part['board']]
    total = sum(len(parts[i]['indices'])//3 for i in body)
    lighter = {}
    full = _images(doc, ONLINE_TEXTURE)
    first = _lighter(parts, body, min(total, ONLINE_TRIANGLES), lighter)
    for keep in MAP_SLOTS:
        image_count, texture_count = _write(doc, output, full, first, keep)
        if image_count <= ONLINE_IMAGES and texture_count <= ONLINE_TEXTURES:
            break
    else:
        return False
    for side in (ONLINE_TEXTURE, 512, 256, 128):
        images = full if side == ONLINE_TEXTURE else _images(doc, side)
        target = min(total, ONLINE_TRIANGLES)
        while True:
            meshes = _lighter(parts, body, target, lighter)
            _write(doc, output, images, meshes, keep)
            if len(meshes) > ONLINE_PRIMITIVES:
                return False
            pixels, elements = online_cost(output)
            if pixels > ONLINE_PIXELS:
                break
            if elements <= ONLINE_ELEMENTS and output.stat().st_size <= ONLINE_UNPACKED and fits_online(output):
                return True
            if target <= 1500:
                break
            target = int(target*.6)
    return False


def _parts(doc):
    """The model's primitives, those of one material (and one set of attributes) merged; the stock board's apart."""
    from converter import BOARD
    skin = doc.doc['skins'][0]
    names = [doc.doc['nodes'][j].get('name', '') for j in skin['joints']]
    groups = {}
    for mesh in doc.doc['meshes']:
        for p in mesh['primitives']:
            require(p.get('mode', 4) == 4, 'Only triangle meshes are supported')
            attrs = {k: doc.accessor(v) for k, v in p['attributes'].items()}
            count = len(attrs['POSITION'])
            indices = doc.accessor(p['indices']).ravel().astype(np.int64) if 'indices' in p else np.arange(count)
            used = attrs['JOINTS_0'][attrs['WEIGHTS_0'] > 1e-6].astype(int) if 'JOINTS_0' in attrs else np.zeros(0, int)
            board = len(used) > 0 and all(names[j] in BOARD for j in set(used.tolist()))
            groups.setdefault((p.get('material'), tuple(sorted(attrs)), board), []).append((attrs, indices))
    parts = []
    for (material, keys, board), items in groups.items():
        offsets = np.cumsum([0]+[len(a['POSITION']) for a, _ in items])
        parts.append({'material': material, 'board': board,
                      'attrs': {k: np.concatenate([a[k] for a, _ in items]) for k in keys},
                      'indices': np.concatenate([i+o for (_, i), o in zip(items, offsets)])})
    return parts


def _lighter(parts, body, target, cache):
    """`parts` with the body's triangles reduced to `target` together (so material edges stay closed); each kept
    vertex is one of the model's own. `cache` keeps each target's result to go on from."""
    total = sum(len(parts[i]['indices'])//3 for i in body)
    if target >= total or not body:
        return parts
    offsets = np.cumsum([0]+[len(parts[i]['attrs']['POSITION']) for i in body])
    if target not in cache:
        positions = np.concatenate([parts[i]['attrs']['POSITION'] for i in body])
        skinned = all('JOINTS_0' in parts[i]['attrs'] and 'WEIGHTS_0' in parts[i]['attrs'] for i in body)
        joints = np.concatenate([parts[i]['attrs']['JOINTS_0'] for i in body]) if skinned else None
        weights = np.concatenate([parts[i]['attrs']['WEIGHTS_0'] for i in body]) if skinned else None
        smaller = [t for t in cache if t > target]
        if smaller:
            triangles, group = cache[min(smaller)]
        else:
            triangles = np.concatenate([parts[i]['indices'].reshape(-1, 3)+o for i, o in zip(body, offsets)])
            group = np.concatenate([np.full(len(parts[i]['indices'])//3, k) for k, i in enumerate(body)])
        triangles, kept = simplify(positions, triangles, target, joints, weights)
        cache[target] = (triangles, group[kept])
    triangles, group = cache[target]
    out = [part for i, part in enumerate(parts) if i not in body]
    for k, i in enumerate(body):
        rows = triangles[group == k]-offsets[k]
        if not len(rows):
            continue
        used = np.unique(rows)
        out.append({'material': parts[i]['material'], 'board': False,
                    'attrs': {name: values[used] for name, values in parts[i]['attrs'].items()},
                    'indices': np.searchsorted(used, rows).ravel()})
    return out


def _images(doc, side):
    """Every image as at most `side` px on its long side, PNG or JPEG, without a colour profile (others' games refuse
    a big one: appearance.rs, 11-07)."""
    import io
    images = {}
    for i, _ in enumerate(doc.doc.get('images', [])):
        data, mime = doc.image(i)
        deep = mime == 'image/png' and len(data) > 24 and data[24] > 8
        with Image.open(io.BytesIO(data)) as picture:
            if (max(picture.size) > side or mime not in ('image/png', 'image/jpeg') or 'icc_profile' in picture.info
                    or deep):
                if picture.mode.startswith('I'):
                    # 16 bits a channel (others' games take 8): scaled, not clipped to white.
                    picture = Image.fromarray((np.asarray(picture, dtype=np.uint32) >> 8).clip(0, 255).astype(np.uint8))
                picture.thumbnail((side, side), Image.LANCZOS)
                out = io.BytesIO()
                if picture.mode in ('RGBA', 'LA', 'P') and picture.convert('RGBA').getextrema()[3][0] < 255:
                    picture.convert('RGBA').save(out, 'PNG', optimize=True); mime = 'image/png'
                else:
                    picture.convert('RGB').save(out, 'JPEG', quality=85); mime = 'image/jpeg'
                data = out.getvalue()
        images[i] = (data, mime)
    return images


def _write(doc, output, images, parts, keep=None):
    """doc's rig with one node drawing `parts`, and only the materials, textures, images and samplers they use; of the
    materials' maps only those in `keep` (None: all). Returns (images, textures) written."""
    import copy
    src = doc.doc
    w = Writer()
    materials = sorted({p['material'] for p in parts if p['material'] is not None})
    material_at = {m: k for k, m in enumerate(materials)}
    w.doc['materials'] = [copy.deepcopy(src['materials'][m]) for m in materials]
    found = []
    def textures_in(obj):
        if isinstance(obj, dict):
            for key, value in list(obj.items()):
                if key.endswith('Texture') and isinstance(value, dict) and 'index' in value:
                    if keep is None or key in keep:
                        found.append(value)
                        continue
                    del obj[key]
                    # A map gone leaves its factor alone: no emission at all, and no metal (glTF's default is 1).
                    if key == 'emissiveTexture':
                        obj.pop('emissiveFactor', None)
                    if key == 'metallicRoughnessTexture':
                        obj['metallicFactor'] = 0
                else:
                    textures_in(value)
        elif isinstance(obj, list):
            for value in obj:
                textures_in(value)
    textures_in(w.doc['materials'])
    textures = sorted({ref['index'] for ref in found})
    texture_at = {t: k for k, t in enumerate(textures)}
    for ref in found:
        ref['index'] = texture_at[ref['index']]
    w.doc['textures'] = [copy.deepcopy(src['textures'][t]) for t in textures]
    sources = sorted({t['source'] for t in w.doc['textures']})
    samplers = sorted({t['sampler'] for t in w.doc['textures'] if 'sampler' in t})
    for t in w.doc['textures']:
        t['source'] = sources.index(t['source'])
        if 'sampler' in t:
            t['sampler'] = samplers.index(t['sampler'])
    w.doc['images'] = [{'bufferView': w.view(images[i][0]), 'mimeType': images[i][1]} for i in sources]
    w.doc['samplers'] = [copy.deepcopy(src['samplers'][s]) for s in samplers]
    nodes = copy.deepcopy(src['nodes'])
    drawn = [i for i, node in enumerate(nodes) if 'mesh' in node]
    skin = copy.deepcopy(src['skins'][nodes[drawn[0]].get('skin', 0)])
    for i in drawn[1:]:
        nodes[i].pop('mesh', None)
        nodes[i].pop('skin', None)
    nodes[drawn[0]].update(mesh=0, skin=0)
    if 'inverseBindMatrices' in skin:
        skin['inverseBindMatrices'] = w.accessor(doc.accessor(skin['inverseBindMatrices']), 'MAT4')
    kinds = {1: 'SCALAR', 2: 'VEC2', 3: 'VEC3', 4: 'VEC4'}
    primitives = []
    for p in parts:
        attrs = {name: w.accessor(values, kinds[values.shape[1]], 5123 if name.startswith('JOINTS_') else 5126)
                 for name, values in sorted(p['attrs'].items())}
        primitive = {'attributes': attrs, 'indices': w.accessor(p['indices'], 'SCALAR', 5125)}
        if p['material'] is not None:
            primitive['material'] = material_at[p['material']]
        primitives.append(primitive)
    scene = copy.deepcopy(src['scenes'][src.get('scene', 0)])
    w.doc.update(nodes=nodes, meshes=[{'name': 'Online_Character', 'primitives': primitives}], skins=[skin],
                 scenes=[scene], scene=0)
    counts = len(w.doc['images']), len(w.doc['textures'])
    w.save(output)
    return counts


def online_cost(path):
    """(texture pixels, accessor elements) as other players' games count them (appearance.rs validate_glb)."""
    import io
    doc = Document(path)
    accessors = doc.doc['accessors']
    elements = 0
    for mesh in doc.doc.get('meshes', []):
        for p in mesh['primitives']:
            vertices = accessors[p['attributes']['POSITION']]['count']
            uses = len(p['attributes'])+sum(len(t) for t in p.get('targets', []))
            drawn = accessors[p['indices']]['count'] if 'indices' in p else vertices
            if 'indices' in p:
                elements += drawn
            normal = accessors[p['attributes']['NORMAL']] if 'NORMAL' in p['attributes'] else {}
            smooth = normal.get('componentType') == 5126 and normal.get('type') == 'VEC3'
            elements += vertices*uses if smooth else drawn*(uses+1)
    for skin in doc.doc.get('skins', []):
        if 'inverseBindMatrices' in skin:
            elements += accessors[skin['inverseBindMatrices']]['count']
    sizes = []
    for i in range(len(doc.doc.get('images', []))):
        with Image.open(io.BytesIO(doc.image(i)[0])) as picture:
            sizes.append(picture.size[0]*picture.size[1])
    decoded = sum(sizes[t['source']] for t in doc.doc.get('textures', []))
    return max(sum(sizes), decoded), elements


def fits_online(path):
    import zlib
    return len(zlib.compress(Path(path).read_bytes(), 6)) <= MAX_ONLINE


def refresh_online(library, reference):
    """Makes online.glb for library entries made before online copies existed, or before their current limits
    (ONLINE_VERSION). A broken entry is skipped."""
    for entry in sorted((Path(library)/'entries').glob('*')):
        manifest = entry/'manifest.json'
        try:
            data = json.loads(manifest.read_text(encoding='utf-8')) if manifest.is_file() else None
        except (OSError, ValueError):
            continue
        old = isinstance(data, dict) and data.get('online_version', 1) < ONLINE_VERSION
        if ((entry/'online.glb').exists() and not old) or not (entry/'character.glb').is_file():
            continue
        try:
            temporary = entry/'online.tmp'
            fits = online_copy(entry/'character.glb', temporary)
            validate_output(temporary, reference)
            os.replace(temporary, entry/'online.glb')
            if isinstance(data, dict):
                data.update(online_bytes=(entry/'online.glb').stat().st_size, online=fits, online_version=ONLINE_VERSION)
                manifest.write_text(json.dumps(data, indent=2), encoding='utf-8')
        except Exception:
            try: (entry/'online.tmp').unlink()
            except OSError: pass


def clean_name(name):
    name = ''.join(c for c in (name or '') if c.isprintable()).strip()
    return name[:64]


def classify(error):
    """(code, plain sentence) for a failed import; the full reason stays in the result's detail."""
    text = str(error)
    if not isinstance(error, ConversionError):
        return 'broken-file', MESSAGES['broken-file']
    if 'can be imported' in text:
        return 'unsupported-file', MESSAGES['unsupported-file']
    if text.startswith(('Unskinned mesh', 'Mesh has no skin weights', 'Missing inverse bind')):
        return 'no-skeleton', MESSAGES['no-skeleton']
    if 'missing:' in text:
        missing = {m.strip() for m in text.split('missing:', 1)[1].split(',')}
        code = 'no-skeleton' if REQUIRED <= missing else 'missing-bones'
        return code, MESSAGES[code]
    if 'exceeds' in text or 'Too many' in text:
        return 'too-big', MESSAGES['too-big']
    if any(t in text for t in ('header', 'Truncated', 'Invalid GLB', 'out of bounds', 'outside its folder', 'Non-finite',
                               'Failed to parse FBX')):
        return 'broken-file', MESSAGES['broken-file']
    return 'unsupported-model', MESSAGES['unsupported-model']


def splat(rgb,depth,corners,world,faces,color,texture,uv,material,light):
    """Triangles about a pixel across, drawn as the pixel under their centre, all at once: a dense model has millions
    (user 11-07, no vertex limit) and one at a time took minutes."""
    height,width=depth.shape
    centre=corners.mean(1)
    x,y,z=np.floor(centre[:,0]).astype(int),np.floor(centre[:,1]).astype(int),centre[:,2]
    pixels=np.broadcast_to(color,(len(faces),4)).copy()
    if texture is not None and uv is not None:
        tex=uv[faces].mean(1)
        tx=np.clip((tex[:,0]%1*texture.shape[1]).astype(int),0,texture.shape[1]-1)
        ty=np.clip((tex[:,1]%1*texture.shape[0]).astype(int),0,texture.shape[0]-1)
        pixels*=texture[ty,tx]
    keep=(x>=0)&(x<width)&(y>=0)&(y<height)
    if material.get('alphaMode')=='MASK':keep&=pixels[:,3]>=material.get('alphaCutoff',.5)
    normal=np.cross(world[faces[:,1]]-world[faces[:,0]],world[faces[:,2]]-world[faces[:,0]])
    normal/=np.maximum(np.linalg.norm(normal,axis=1,keepdims=True),1e-10)
    shade=.45+.55*np.abs(normal@light)
    at=np.flatnonzero(keep)
    order=at[np.lexsort((-z[at],y[at]*width+x[at]))]
    key=(y*width+x)[order]
    nearest=order[np.r_[True,key[1:]!=key[:-1]]] if len(order) else order
    nearest=nearest[z[nearest]>depth[y[nearest],x[nearest]]]
    rgb[y[nearest],x[nearest]]=pixels[nearest,:3]*shade[nearest,None]
    depth[y[nearest],x[nearest]]=z[nearest]


def thumbnail(path, output, width=256, height=320):
    doc=Document(path)
    items=[]
    for node in doc.doc['nodes']:
        if 'mesh' not in node:
            continue
        for p in doc.doc['meshes'][node['mesh']]['primitives']:
            pos=doc.accessor(p['attributes']['POSITION'])
            idx=doc.accessor(p['indices']).ravel().reshape(-1,3).astype(int)
            material=doc.doc.get('materials',[])[p['material']] if 'material' in p else {}
            pbr=material.get('pbrMetallicRoughness',{})
            color=np.asarray(pbr.get('baseColorFactor',[.65,.72,.8,1]))
            texture=None
            if 'baseColorTexture' in pbr:
                import io
                data,_=doc.image(doc.doc['textures'][pbr['baseColorTexture']['index']]['source'])
                with Image.open(io.BytesIO(data)) as image:
                    image.thumbnail((1024,1024))
                    texture=np.asarray(image.convert('RGBA'))/255.
            uv=doc.accessor(p['attributes']['TEXCOORD_0']) if 'TEXCOORD_0' in p['attributes'] else None
            items.append((pos,idx,color,texture,uv,material))
    require(items,'Cannot preview an empty model')
    angle=.22
    basis=np.array([[np.cos(angle),0,-np.sin(angle)], [0,1,0], [np.sin(angle),0,np.cos(angle)]])
    all_points=np.concatenate([p for p,*_ in items])@basis.T
    low,high=all_points.min(0),all_points.max(0)
    scale=min((width-24)/max(high[0]-low[0],.01),(height-24)/max(high[1]-low[1],.01))
    centre=(high+low)/2
    rgb=np.zeros((height,width,3),dtype=float)+np.array([.055,.075,.11])
    depth=np.full((height,width),-np.inf)
    light=np.array([.3,.6,1]);light/=np.linalg.norm(light)
    for pos,idx,color,texture,uv,material in items:
        world=pos@basis.T
        points=(world-centre)*scale
        points[:,0]+=width/2;points[:,1]=height/2-points[:,1]
        corners=points[idx]
        small=(np.ptp(corners[:,:,0],axis=1)<1.5)&(np.ptp(corners[:,:,1],axis=1)<1.5)
        if small.any():
            splat(rgb,depth,corners[small],world,idx[small],color,texture,uv,material,light)
        for face in idx[~small]:
            tri=points[face];a,b,c=tri[:,:2]
            xmin=max(0,int(np.floor(tri[:,0].min())));xmax=min(width-1,int(np.ceil(tri[:,0].max())))
            ymin=max(0,int(np.floor(tri[:,1].min())));ymax=min(height-1,int(np.ceil(tri[:,1].max())))
            if xmin>xmax or ymin>ymax:continue
            denom=(b[1]-c[1])*(a[0]-c[0])+(c[0]-b[0])*(a[1]-c[1])
            if abs(denom)<1e-8:continue
            yy,xx=np.mgrid[ymin:ymax+1,xmin:xmax+1];xx=xx+.5;yy=yy+.5
            w0=((b[1]-c[1])*(xx-c[0])+(c[0]-b[0])*(yy-c[1]))/denom
            w1=((c[1]-a[1])*(xx-c[0])+(a[0]-c[0])*(yy-c[1]))/denom
            w2=1-w0-w1
            z=w0*tri[0,2]+w1*tri[1,2]+w2*tri[2,2]
            visible=(w0>=0)&(w1>=0)&(w2>=0)&(z>depth[ymin:ymax+1,xmin:xmax+1])
            if not visible.any():continue
            pixels=np.broadcast_to(color,(*xx.shape,4)).copy()
            if texture is not None and uv is not None:
                tex=w0[...,None]*uv[face[0]]+w1[...,None]*uv[face[1]]+w2[...,None]*uv[face[2]]
                tx=np.clip((tex[...,0]%1*texture.shape[1]).astype(int),0,texture.shape[1]-1)
                ty=np.clip((tex[...,1]%1*texture.shape[0]).astype(int),0,texture.shape[0]-1)
                pixels*=texture[ty,tx]
            if material.get('alphaMode')=='MASK':visible&=pixels[...,3]>=material.get('alphaCutoff',.5)
            normal=np.cross(world[face[1]]-world[face[0]],world[face[2]]-world[face[0]])
            normal/=max(np.linalg.norm(normal),1e-10)
            shade=.45+.55*abs(np.dot(normal,light))
            rgb[ymin:ymax+1,xmin:xmax+1][visible]=(pixels[...,:3]*shade)[visible]
            depth[ymin:ymax+1,xmin:xmax+1][visible]=z[visible]
    Image.fromarray(np.uint8(np.clip(rgb,0,1)*255)).save(output)


def import_model(source,reference,library,tool,profile=None,name=None):
    source,reference,library=Path(source),Path(reference),Path(library)
    digest=hashlib.sha256((sha(source)+sha(reference)+json.dumps(profile,sort_keys=True)+'library-v1').encode()).hexdigest()
    entries=library/'entries';entries.mkdir(parents=True,exist_ok=True)
    target=entries/digest
    if target.exists():
        require((target/'manifest.json').is_file() and (target/'preview.png').is_file(), 'Existing library entry is incomplete')
        validate_output(target/'character.glb',reference)
        return digest
    with tempfile.TemporaryDirectory(prefix='.import-',dir=library) as temp:
        staging=Path(temp)/'entry'
        # Already converted stock-rig GLBs are accepted as well as Mixamo exports.
        ready=False
        if source.suffix.lower()=='.glb':
            try:validate_output(source,reference);ready=True
            except (ValueError,KeyError):pass
        if ready:
            staging.mkdir();shutil.copy2(source,staging/'character.glb');shutil.copy2(source,staging/'source.glb')
        else:
            convert_file(source,reference,staging,tool,profile,keep_source=True)
        thumbnail(staging/'character.glb',staging/'preview.png')
        fits=online_copy(staging/'character.glb',staging/'online.glb')
        validate_output(staging/'online.glb',reference)
        metadata={'version':1,'id':digest,'name':clean_name(name) or clean_name(source.stem) or 'Imported model',
                  'online_bytes':(staging/'online.glb').stat().st_size,'online':fits,'online_version':ONLINE_VERSION,
                  'source_sha256':sha(source),'reference_sha256':sha(reference),
                  'created_utc':datetime.now(timezone.utc).isoformat()}
        (staging/'manifest.json').write_text(json.dumps(metadata,indent=2),encoding='utf-8')
        staging.rename(target)
    return digest


def run(args,app):
    result={'status':'cancelled'}
    try:
        require(args.result is not None and args.reference is not None,'Import needs result and reference paths')
        if getattr(args,'refresh_online',None):
            refresh_online(args.refresh_online,args.reference)
            result={'status':'ready'}
            return 0
        source=args.files[0] if args.files else None
        if source is None:
            import tkinter as tk
            from tkinter import filedialog
            root=tk.Tk();root.withdraw();root.attributes('-topmost',True)
            try:
                name=filedialog.askopenfilename(title='Import a character',
                    filetypes=[('Character models','*.fbx *.glb *.gltf *.vrm')],parent=root)
                source=Path(name) if name else None
            finally:root.destroy()
        if source:
            profile_path=args.profile or app/'calibration.json'
            profile=json.loads(profile_path.read_text(encoding='utf-8')) if profile_path.is_file() else None
            if profile and profile['reference_sha256']!=sha(args.reference):profile=None
            identity=import_model(source,args.reference,args.library_import,
                                  args.fbx_tool or app/'tools/FBX2glTF.exe',profile,getattr(args,'name',None))
            manifest=json.loads((Path(args.library_import)/'entries'/identity/'manifest.json').read_text(encoding='utf-8'))
            result={'status':'ready','id':identity,'online':manifest.get('online',True)}
    except Exception as error:
        code,message=classify(error)
        result={'status':'error','code':code,'message':message,'detail':str(error)[:2000]}
    finally:
        write_result(args,result)
    return 1 if result['status']=='error' else 0


def write_result(args,result):
    if args.result:
        args.result.parent.mkdir(parents=True,exist_ok=True)
        temporary=args.result.with_suffix('.tmp')
        temporary.write_text(json.dumps(result),encoding='utf-8');os.replace(temporary,args.result)
