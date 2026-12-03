"""Fit a Mixamo bind mesh to the installed Skate render rig. No runtime edits."""
import copy
import hashlib
import json
import os
import shutil
import subprocess
import tempfile
from pathlib import Path

import re

import numpy as np

from glb import ConversionError, Document, Writer, require, clean_node_transform, pack_gltf

SUPPORTED = ('.fbx', '.glb', '.gltf', '.vrm')

VERSION = 1
MAP = {'hips':'HIPS', 'spine':'SPINE', 'spine1':'SPINE1', 'spine2':'SPINE3',
       'neck':'NECK', 'head':'HEAD'}
for side in ('left', 'right'):
    for part in ('shoulder', 'arm', 'forearm', 'hand', 'upleg', 'leg', 'foot', 'toebase'):
        MAP[side+part] = (side+part).upper()
# Rigs with one or two torso bones leave spine1 (and spine2) to the stock rig.
REQUIRED = set(MAP) - {'lefttoebase', 'righttoebase', 'spine1', 'spine2'}
BOARD = {'SKATEBOARD_ROOT', 'TRUCK_FRONT', 'TRUCK_BACK', 'LEFT_WHEELFRONT',
         'RIGHT_WHEELFRONT', 'LEFT_WHEELBACK', 'RIGHT_WHEELBACK'}


FIT_SLICE = 65536


def sha(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def key(name):
    # Mixamo prefixes may include a namespace number.
    name = name.rsplit(':', 1)[-1].lower()
    return name


# Common humanoid rigs (Mixamo, AccuRIG/Character Creator, Unreal, VRChat, Unity, Rigify, Biped) name the same body
# parts differently; these words map to MAP's parts. Twist/roll/finger bones match none and fold into their parent.
PARTS = {'shoulder':'shoulder', 'clavicle':'shoulder', 'collar':'shoulder',
         'arm':'arm', 'upperarm':'arm',
         'forearm':'forearm', 'lowerarm':'forearm', 'elbow':'forearm',
         'hand':'hand', 'wrist':'hand',
         'upleg':'upleg', 'upperleg':'upleg', 'thigh':'upleg',
         'leg':'leg', 'lowerleg':'leg', 'calf':'leg', 'shin':'leg', 'knee':'leg',
         'foot':'foot', 'ankle':'foot',
         'toebase':'toebase', 'toe':'toebase', 'toes':'toebase', 'toe0':'toebase', 'ball':'toebase'}
LOWER_LEG = {'lowerleg', 'calf', 'shin', 'knee'}
UPPER_LEG = {'upleg', 'upperleg', 'thigh'}
SPINE = re.compile(r'(spine|chest|upperchest|waist|torso|abdomen)\d*$')
CENTRE = [(re.compile(r'(hips?|pelvis)$'), 'hips'), (re.compile(r'neck(twist)?\d*$'), 'neck'),
          (re.compile(r'head$'), 'head')]
VRM_BONES = {'hips':'hips', 'spine':'spine', 'chest':'spine', 'upperChest':'spine', 'neck':'neck', 'head':'head'}
for _side in ('left', 'right'):
    VRM_BONES.update({_side+'Shoulder':_side+'shoulder', _side+'UpperArm':_side+'arm',
                      _side+'LowerArm':_side+'forearm', _side+'Hand':_side+'hand',
                      _side+'UpperLeg':_side+'upleg', _side+'LowerLeg':_side+'leg',
                      _side+'Foot':_side+'foot', _side+'Toes':_side+'toebase'})


def bone_words(name):
    """(side or None, joined words) of a bone name, without rig prefixes, separators or segment numbers."""
    n = re.split(r'[:|]', name)[-1].strip().lower()
    n = re.sub(r'^(mixamorig\d*|cc_base_|def-|bip0*1\s+|j_bip_)', '', n)
    tokens = [t for t in re.split(r'[\s_.\-]+', n) if t and not t.isdigit()]
    side, rest = None, []
    for t in tokens:
        if t in ('l', 'left', 'r', 'right'):
            side = side or ('left' if t[0] == 'l' else 'right')
        elif t != 'c':
            rest.append(t)
    word = ''.join(rest)
    if side is None:
        m = re.match(r'(left|right)(.+)$', word)
        if m:
            side, word = m.groups()
    return side, word


def is_mixamo(doc):
    return any('mixamorig' in n.get('name', '').lower() for n in doc.doc['nodes'])


def depth(doc, i):
    d = 0
    while i in doc.parents:
        i, d = doc.parents[i], d+1
    return d


def topmost(doc, part, nodes):
    """Of several bones naming one part, the one the others hang from (twist chains); unrelated ones are ambiguous."""
    nodes = sorted(set(nodes), key=lambda i: depth(doc, i))
    for i in nodes[1:]:
        parent = doc.parents.get(i)
        while parent is not None and parent != nodes[0]:
            parent = doc.parents.get(parent)
        require(parent == nodes[0], 'Ambiguous duplicated bone: '+part)
    return nodes[0]


def spine_chain(doc, nodes, hips=None):
    """spine, spine1, spine2 from the torso bones, bottom to top (hierarchy depth, then distance from the hips):
    with two, they map to spine and spine2."""
    origin = doc.worlds[hips][:3, 3] if hips is not None else np.zeros(3)
    chain = sorted(set(nodes), key=lambda i: (depth(doc, i), float(np.linalg.norm(doc.worlds[i][:3, 3]-origin))))
    if not chain:
        return {}
    if len(chain) == 1:
        return {'spine':chain[0]}
    if len(chain) == 2:
        return {'spine':chain[0], 'spine2':chain[1]}
    return {'spine':chain[0], 'spine1':chain[len(chain)//2], 'spine2':chain[-1]}


def vrm_bones(doc):
    ext = doc.doc.get('extensions', {})
    if 'VRMC_vrm' in ext:
        bones = {b:v.get('node') for b, v in ext['VRMC_vrm'].get('humanoid', {}).get('humanBones', {}).items()}
    elif 'VRM' in ext:
        bones = {b.get('bone'):b.get('node') for b in ext['VRM'].get('humanoid', {}).get('humanBones', [])}
    else:
        return None
    count = len(doc.doc['nodes'])
    return {b:n for b, n in bones.items() if isinstance(n, int) and 0 <= n < count}


def recognise(doc):
    """MAP part -> node index for any of the common humanoid rigs (VRM's own bone list wins over names)."""
    found, torso = {}, []
    vrm = vrm_bones(doc)
    if vrm is not None:
        for bone, node in vrm.items():
            part = VRM_BONES.get(bone)
            if part == 'spine':
                torso.append(node)
            elif part:
                found.setdefault(part, []).append(node)
    else:
        rigify = any(n.get('name', '').lower().startswith('def-spine') for n in doc.doc['nodes'])
        words = {}
        for i, n in enumerate(doc.doc['nodes']):
            if 'mesh' in n or not n.get('name'):
                continue
            name = n['name']
            if rigify and re.fullmatch(r'def-spine(\.\d+)?', name.lower()):
                segment = int(name.split('.')[1]) if '.' in name else 0
                part = {0:'hips', 4:'neck', 5:'neck', 6:'head'}.get(segment)
                if part:
                    found.setdefault(part, []).append(i)
                elif segment <= 3:
                    torso.append(i)
                continue
            side, word = bone_words(name)
            if side and word in PARTS:
                words.setdefault(side, []).append((word, i))
            elif side is None:
                if SPINE.fullmatch(word):
                    torso.append(i)
                for pattern, part in CENTRE:
                    if pattern.fullmatch(word):
                        found.setdefault(part, []).append(i)
        for side, items in words.items():
            present = {w for w, _ in items}
            # VRChat-style "Left leg" + "Left knee": there "leg" is the thigh.
            thigh_is_leg = bool(present & LOWER_LEG - {'leg'}) and not present & UPPER_LEG
            for word, i in items:
                part = 'upleg' if word == 'leg' and thigh_is_leg else PARTS[word]
                found.setdefault(side+part, []).append(i)
    result = {part:topmost(doc, part, nodes) for part, nodes in found.items()}
    result.update(spine_chain(doc, torso, result.get('hips')))
    return result


def named_nodes(doc):
    result = recognise(doc)
    require(REQUIRED <= result.keys(), 'Not a supported humanoid skeleton; missing: '+
            ', '.join(sorted(REQUIRED-result.keys())))
    for k in result.keys() - {'hips'}:
        parent = doc.parents.get(result[k])
        ancestors = set()
        while parent is not None:
            ancestors.add(parent)
            parent = doc.parents.get(parent)
        require(result['hips'] in ancestors, k+' is outside the hip hierarchy')
    return result


def bind_worlds(doc):
    """Derive bind globals from skin matrices, not frame-zero animation."""
    result = {}
    for ni, node in enumerate(doc.doc['nodes']):
        if 'mesh' not in node:
            continue
        require('skin' in node, 'Unskinned mesh: '+node.get('name', str(ni)))
        skin = doc.doc['skins'][node['skin']]
        require('inverseBindMatrices' in skin, 'Missing inverse bind matrices')
        matrices = doc.accessor(skin['inverseBindMatrices'])
        require(len(matrices) == len(skin['joints']), 'Inverse bind count mismatch')
        for ji, joint in enumerate(skin['joints']):
            inverse = matrices[ji].reshape(4, 4).T
            require(abs(np.linalg.det(inverse)) > 1e-12, 'Singular skin bind')
            world = doc.worlds[ni] @ np.linalg.inv(inverse)
            if joint in result:
                require(np.allclose(result[joint], world, atol=1e-5, rtol=1e-4),
                        'Meshes disagree about a bone bind pose')
            result[joint] = world
    # Unweighted endpoints inherit the nearest known bind transform.
    def solve(i):
        if i in result:
            return result[i]
        parent = doc.parents.get(i)
        result[i] = (solve(parent) @ np.linalg.inv(doc.worlds[parent]) @ doc.worlds[i]
                     if parent is not None else doc.worlds[i])
        return result[i]
    for i in range(len(doc.doc['nodes'])):
        solve(i)
    return result


def mesh_bounds(doc, exclude_board=False):
    points = []
    for ni, node in enumerate(doc.doc['nodes']):
        if 'mesh' not in node:
            continue
        for p in doc.doc['meshes'][node['mesh']]['primitives']:
            name = doc.doc.get('materials', [])[p['material']].get('name', '') if 'material' in p else ''
            if exclude_board and name in ('Retail_SkateBoard', 'Retail_SkateTruck', 'Retail_SkateWheel'):
                continue
            pos = doc.accessor(p['attributes']['POSITION'])
            points.append(pos @ doc.worlds[ni][:3, :3].T + doc.worlds[ni][:3, 3])
    require(points, 'No character geometry')
    return np.concatenate(points)


def normalization(doc, ref, binds, names):
    """Resolve body axes from landmarks, then height/ground, avoiding unit guesses."""
    p = lambda k: binds[names[k]][:3, 3]
    up = p('head')-p('hips')
    require(np.linalg.norm(up)>1e-8, 'Degenerate head/hip landmarks')
    up /= np.linalg.norm(up)
    right = p('leftarm')-p('rightarm')  # stock anatomical left is positive X
    right -= up*np.dot(right, up)
    require(np.linalg.norm(right) > 1e-8, 'Degenerate shoulder landmarks')
    right /= np.linalg.norm(right)
    forward = np.cross(right, up)
    rotation = np.stack([right, up, forward])
    points = mesh_bounds(doc) @ rotation.T
    target = mesh_bounds(ref, True)
    height = np.ptp(points[:, 1])
    require(height > 1e-6, 'Degenerate character height')
    scale = np.ptp(target[:, 1])/height
    matrix = np.eye(4)
    matrix[:3, :3] = rotation*scale
    hip = rotation @ p('hips')*scale
    matrix[:3, 3] = [-hip[0], target[:, 1].min()-points[:, 1].min()*scale, -hip[2]]
    return matrix, scale


def source_skin(doc, primitive, skin):
    attrs = primitive['attributes']
    require('JOINTS_0' in attrs and 'WEIGHTS_0' in attrs, 'Mesh has no skin weights')
    require(not any(k.startswith(('JOINTS_', 'WEIGHTS_')) and k[-1] not in '01' for k in attrs),
            'More than eight source influences are unsupported')
    js, ws = [], []
    for channel in (0, 1):
        j, w = 'JOINTS_'+str(channel), 'WEIGHTS_'+str(channel)
        require((j in attrs) == (w in attrs), 'Unpaired skin attributes')
        if j in attrs:
            js.append(doc.accessor(attrs[j]).astype(np.int64))
            ws.append(doc.accessor(attrs[w]).astype(float))
    joints, weights = np.concatenate(js, axis=1), np.concatenate(ws, axis=1)
    require((joints >= 0).all() and (joints < len(skin['joints'])).all(), 'Invalid joint index')
    require((weights >= 0).all() and (weights.sum(axis=1) > 1e-8).all(), 'Invalid skin weights')
    return joints, weights/weights.sum(axis=1, keepdims=True)


def reference_rig(ref):
    require(len(ref.doc.get('skins', [])) == 1, 'Stock reference must have one shared skin')
    skin = ref.doc['skins'][0]
    names = [ref.doc['nodes'][i].get('name', '').upper() for i in skin['joints']]
    require(len(names) == len(set(names)) and set(MAP.values()) <= set(names),
            'Reference is not a complete supported stock render rig')
    require(len(names) <= 256, 'Stock rig exceeds renderer joint limit')
    inverse = ref.accessor(skin['inverseBindMatrices']).reshape(-1, 4, 4).transpose(0, 2, 1)
    require(len(inverse) == len(names), 'Stock inverse bind count mismatch')
    for j, inv in zip(skin['joints'], inverse):
        require(np.allclose(ref.worlds[j] @ inv, np.eye(4), atol=2e-4),
                'Stock reference is not in its mesh bind pose')
    return skin, names, inverse


def create_profile(source, reference):
    doc, ref = Document(source), Document(reference)
    reference_rig(ref)
    names, binds = named_nodes(doc), bind_worlds(doc)
    norm, scale = normalization(doc, ref, binds, names)
    # Round-trip pairing is meaningful only when the same exported mesh returned.
    # Bounding-box calibration avoids hip fitting shifts in the paired source.
    src_points, ref_points = mesh_bounds(doc), mesh_bounds(ref, True)
    src_box = np.stack([src_points.min(axis=0), src_points.max(axis=0)])
    ref_box = np.stack([ref_points.min(axis=0), ref_points.max(axis=0)])
    scale = float(np.ptp(ref_points[:,1])/np.ptp(src_points[:,1]))
    fit = np.eye(4)
    fit[:3, :3] *= scale
    fit[:3, 3] = ref_box.mean(axis=0)-src_box.mean(axis=0)*scale
    require(np.max(np.abs((src_box*scale+fit[:3, 3])-ref_box)) < 0.015,
            'Calibration is not the returned stock mesh (bounds differ by over 1.5 cm)')
    return {'version':VERSION, 'reference_sha256':sha(reference), 'source_sha256':sha(source),
            'normalization_scale':scale,
            'bones':{k:(fit@binds[i]).tolist() for k, i in names.items()},
            'note':'Private paired-stock calibration; contains no mesh or textures.'}


def fallback_targets(ref, names, binds, norm):
    """Anatomical aim frames for non-calibrated use. Never apply stock bone roll to Mixamo axes."""
    _, target_names, inverse = reference_rig(ref)
    stock = {n:np.linalg.inv(m) for n,m in zip(target_names, inverse)}
    torso = [k for k in ('hips', 'spine', 'spine1', 'spine2', 'neck', 'head') if k in names]
    child = dict(zip(torso, torso[1:]))
    for s in ('left', 'right'):
        child.update({s+'shoulder':s+'arm', s+'arm':s+'forearm', s+'forearm':s+'hand',
                      s+'upleg':s+'leg', s+'leg':s+'foot', s+'foot':s+'toebase'})
    targets, turned = {}, {}
    def rotation_between(a, b):
        a, b = a/np.linalg.norm(a), b/np.linalg.norm(b)
        v, c = np.cross(a, b), np.dot(a, b)
        require(c > -0.99, 'Reversed limb in reference pose; export Mixamo T-pose')
        k = np.array([[0,-v[2],v[1]], [v[2],0,-v[0]], [-v[1],v[0],0]])
        return np.eye(3)+k+k@k/(1+c)
    for k, target in MAP.items():
        if k not in names:
            continue
        src = norm@binds[names[k]]
        src[:3,:3] /= np.linalg.norm(src[:3,:3],axis=0)
        result = src.copy()
        result[:3, 3] = stock[target][:3, 3]
        if k in child and child[k] in names:
            src_direction = (norm@binds[names[child[k]]])[:3,3]-src[:3,3]
            dst_direction = stock[MAP[child[k]]][:3,3]-result[:3,3]
            if min(np.linalg.norm(src_direction), np.linalg.norm(dst_direction)) > 1e-6:
                turned[k] = rotation_between(src_direction, dst_direction)
                result[:3,:3] = turned[k]@src[:3,:3]
        elif k.endswith('hand') and k[:-4]+'forearm' in turned:
            # Nothing to aim a hand at: it turns with its forearm (an A-pose arm swung up keeps its wrist straight).
            result[:3,:3] = turned[k[:-4]+'forearm']@src[:3,:3]
        targets[k] = result
    return targets


def convert_glb(source, reference, output, profile=None, include_board=True):
    doc, ref = Document(source), Document(reference)
    ref_skin, target_names, inverse = reference_rig(ref)
    # The stock export contains ~1e-16 numerical residue in the affine row.
    # glTF requires this row to be exactly (0,0,0,1).
    require(np.allclose(inverse[:,3,:],[0,0,0,1],atol=1e-7), 'Non-affine stock inverse binds')
    inverse[:,3,:] = [0,0,0,1]
    names, binds = named_nodes(doc), bind_worlds(doc)
    part_of = {i:k for k, i in names.items()}
    norm, scale = normalization(doc, ref, binds, names)
    if profile and not is_mixamo(doc):
        # A calibration holds Mixamo bone axes; other rigs' axes differ, so they use the anatomical fit.
        profile = None
    report = {'version':VERSION, 'source_sha256':sha(source), 'reference_sha256':sha(reference),
              'mode':'fit_to_stock_proportions', 'scale':float(scale), 'warnings':[],
              'vertices':0, 'triangles':0, 'collapsed_bones':{}, 'max_discarded_weight':0.0}
    if profile:
        require(profile.get('version') == VERSION and profile['reference_sha256'] == sha(reference),
                'Calibration belongs to another stock reference or converter version')
        targets = {k:np.asarray(v,dtype=float) for k,v in profile['bones'].items()}
        require(REQUIRED <= targets.keys(), 'Incomplete calibration')
        # Calibration is world-space in metres; strip source export scale from its bone axes.
        for m in targets.values():
            require(m.shape == (4,4) and np.isfinite(m).all(), 'Invalid calibration matrix')
            m[:3,:3] /= np.linalg.norm(m[:3,:3], axis=0)
        target_length = np.linalg.norm(targets['head'][:3,3]-targets['hips'][:3,3])
        source_length = np.linalg.norm(binds[names['head']][:3,3]-binds[names['hips']][:3,3])
        fitted_scale = target_length/source_length
        norm[:3,:] *= fitted_scale/scale
        scale = fitted_scale
        report['scale'] = float(scale)
        report['calibrated'] = True
    else:
        targets = fallback_targets(ref, names, binds, norm)
        report['calibrated'] = False
        report['warnings'].append('No paired calibration: generic anatomical fitting needs visual review.')
    normalized = {}
    for i, m in binds.items():
        m = norm@m
        lengths = np.linalg.norm(m[:3,:3],axis=0)
        require((lengths>1e-10).all(), 'Degenerate bind axes')
        m[:3,:3] /= lengths
        require(np.allclose(m[:3,:3].T@m[:3,:3],np.eye(3),atol=1e-3) and
                np.linalg.det(m[:3,:3])>0, 'Sheared or mirrored bind rig is unsupported')
        normalized[i] = m
    target_index = {name:i for i,name in enumerate(target_names)}
    def mapped(i):
        original = i
        while i not in part_of:
            require(i in doc.parents, 'Weighted bone cannot map to stock: '+doc.doc['nodes'][original].get('name',''))
            i = doc.parents[i]
        k = part_of[i]
        if original != i:
            report['collapsed_bones'][doc.doc['nodes'][original]['name']] = MAP[k]
        return i, k, target_index[MAP[k]]
    writer = Writer()
    writer.materials_from(doc)
    primitives = []
    for ni,node in enumerate(doc.doc['nodes']):
        if 'mesh' not in node:
            continue
        skin = doc.doc['skins'][node['skin']]
        matrices, mapped_joints = [], []
        for joint in skin['joints']:
            ancestor,k,ti = mapped(joint)
            # Unavailable destination fingers/endpoints follow the mapped ancestor.
            use = joint if part_of.get(joint) in targets else ancestor
            tk = part_of[use]
            matrices.append(targets[tk] @ np.linalg.inv(normalized[use]) @ norm @ doc.worlds[ni])
            mapped_joints.append(ti)
        matrices = np.asarray(matrices)
        require(np.isfinite(matrices).all(), 'Invalid fit transforms')
        for p in doc.doc['meshes'][node['mesh']]['primitives']:
            require(p.get('mode',4) == 4, 'Only triangle meshes are supported')
            require(not p.get('targets'), 'Blendshapes are not supported by version 1; export the neutral mesh')
            attrs = p['attributes']
            require('NORMAL' in attrs, 'Normals are missing')
            positions, normals = doc.accessor(attrs['POSITION']), doc.accessor(attrs['NORMAL'])
            joints, weights = source_skin(doc,p,skin)
            require(len(positions)==len(normals)==len(joints), 'Attribute lengths differ')
            # No vertex limit (user 11-07: others get a lighter online copy); the fit runs in slices so its per-vertex
            # matrices stay a few MB whatever the model's size.
            count = len(positions)
            fitted, normal_fit = np.empty((count,3)), np.empty((count,3))
            output_joints, output_weights = np.empty((count,4),dtype=np.int64), np.empty((count,4))
            for s in range(0, count, FIT_SLICE):
                e = min(s+FIT_SLICE, count)
                blended = np.einsum('vi,vijk->vjk', weights[s:e], matrices[joints[s:e]])
                require((np.linalg.det(blended[:,:3,:3]) > 1e-10).all(),
                        'Fit folds or collapses the mesh; export a neutral T-pose')
                fitted[s:e] = np.einsum('vij,vj->vi',blended[:,:3,:3],positions[s:e])+blended[:,:3,3]
                bent = np.einsum('vij,vj->vi',np.linalg.inv(blended[:,:3,:3]).transpose(0,2,1),normals[s:e])
                normal_fit[s:e] = bent/np.maximum(np.linalg.norm(bent,axis=1,keepdims=True),1e-12)
                merged = np.zeros((e-s,len(target_names)))
                for column in range(joints.shape[1]):
                    np.add.at(merged,(np.arange(e-s),np.asarray(mapped_joints)[joints[s:e,column]]),weights[s:e,column])
                kept = np.argsort(-merged,axis=1,kind='stable')[:,:4]
                kept_weights = np.take_along_axis(merged,kept,axis=1)
                discarded = 1-kept_weights.sum(axis=1)
                report['max_discarded_weight'] = max(report['max_discarded_weight'],float(discarded.max()))
                require(discarded.max() <= 0.1, 'Reducing to four weights loses over 10%; simplify skin weights first')
                kept_weights /= kept_weights.sum(axis=1,keepdims=True)
                kept[kept_weights==0] = 0
                output_joints[s:e], output_weights[s:e] = kept, kept_weights
            out_attrs = {'POSITION':writer.accessor(fitted,'VEC3'), 'NORMAL':writer.accessor(normal_fit,'VEC3'),
                         'JOINTS_0':writer.accessor(output_joints,'VEC4',5123),
                         'WEIGHTS_0':writer.accessor(output_weights,'VEC4')}
            for name in ('TEXCOORD_0','TEXCOORD_1','COLOR_0'):
                if name in attrs:
                    values = doc.accessor(attrs[name])
                    require(len(values)==len(positions), 'Attribute length differs: '+name)
                    out_attrs[name] = writer.accessor(values,'VEC'+str(values.shape[1]))
            indices = doc.accessor(p['indices']).ravel() if 'indices' in p else np.arange(len(positions))
            require(len(indices)%3==0 and indices.min()>=0 and indices.max()<len(positions),'Invalid triangle indices')
            out = {'attributes':out_attrs,'indices':writer.accessor(indices,'SCALAR',5125)}
            if 'material' in p:
                out['material'] = p['material']
            primitives.append(out)
            report['vertices'] += len(positions)
            report['triangles'] += len(indices)//3
    if include_board:
        offset = writer.materials_from(ref)
        for mesh in ref.doc['meshes']:
            for p in mesh['primitives']:
                attrs = p['attributes']
                js = ref.accessor(attrs['JOINTS_0']).astype(int)
                ws = ref.accessor(attrs['WEIGHTS_0'])
                used = set(js[ws>1e-6].ravel())
                if used and all(target_names[j] in BOARD for j in used):
                    out_attrs = {}
                    for name in ('POSITION','NORMAL','TEXCOORD_0','TEXCOORD_1','JOINTS_0','WEIGHTS_0'):
                        if name in attrs:
                            a = ref.doc['accessors'][attrs[name]]
                            values = ref.accessor(attrs[name])
                            if name=='JOINTS_0':
                                values[ws==0] = 0
                            out_attrs[name] = writer.accessor(values,a['type'],5123 if name=='JOINTS_0' else 5126)
                    primitives.append({'attributes':out_attrs,'indices':writer.accessor(ref.accessor(p['indices']).ravel(),'SCALAR',5125),
                                       'material':p['material']+offset})
    # A single shared rig/skin also works with the older binder which binds one skin.
    nodes = []
    node_map = {}
    for i,n in enumerate(ref.doc['nodes']):
        if 'mesh' not in n:
            node_map[i] = len(nodes)
            nodes.append({'name':n.get('name',''),**clean_node_transform(n)})
    for i,oi in node_map.items():
        children = [node_map[c] for c in ref.doc['nodes'][i].get('children',[]) if c in node_map]
        if children:
            nodes[oi]['children'] = children
    roots = [node_map[i] for i in node_map if i not in ref.parents]
    mesh_node = len(nodes)
    nodes.append({'name':'Imported_Skater','mesh':0,'skin':0})
    roots.append(mesh_node)
    writer.doc.update(nodes=nodes,meshes=[{'name':'Converted_Character','primitives':primitives}],
                      skins=[{'joints':[node_map[j] for j in ref_skin['joints']],
                              'inverseBindMatrices':writer.accessor(inverse.transpose(0,2,1).reshape(-1,16),'MAT4')}],
                      scenes=[{'nodes':roots}],scene=0)
    report['board_included'] = include_board
    report['warnings'].append('Fits stock proportions; fingers collapse to hands. Contact/deformation quality needs in-game review.')
    if include_board:
        report['warnings'].append('Stock board normal maps use engine-generated tangent space, as in the original asset.')
    if doc.doc.get('animations'):
        report['warnings'].append('Source animations omitted; the engine supplies stock skating poses.')
    writer.save(output)
    validate_output(output,reference)
    return report


def validate_output(path, reference):
    doc, ref = Document(path), Document(reference)
    _, names, inverse = reference_rig(doc)
    _, expected, ref_inverse = reference_rig(ref)
    require(names==expected and np.allclose(inverse,ref_inverse,atol=1e-7), 'Output rig differs from stock')
    require('animations' not in doc.doc, 'Unexpected imported animation')
    for mesh in doc.doc['meshes']:
        for p in mesh['primitives']:
            positions = doc.accessor(p['attributes']['POSITION'])
            joints, weights = source_skin(doc,p,doc.doc['skins'][0])
            require(len(joints)==len(positions) and joints.shape[1]==4,'Invalid output skin')
            require(np.allclose(doc.accessor(p['attributes']['WEIGHTS_0']).sum(axis=1),1,atol=1e-5),'Weights not normalized')
            indices = doc.accessor(p['indices'])
            require(indices.max()<len(positions),'Invalid output index')
    for i in range(len(doc.doc.get('images',[]))):
        doc.image(i)


# Image names an FBX keeps (binary: after a length; ASCII: quoted), with whatever folder or drive came before them.
IMAGE_NAME = re.compile(rb'\.(?:png|jpe?g|tga|bmp|tiff?|psd|dds|gif|webp)(?![a-z0-9])', re.I)
NAME_STOP = re.compile(rb'[\x00-\x1f"*?<>|]')
# What a GLB may carry (glb.py); other formats stay missing, as before.
STAGED = ('.png', '.jpg', '.jpeg')


def texture_key(name):
    """A texture's name without case, spacing or extension: model sites turn 'Lens 1' into 'Lens_1'."""
    return re.sub(r'[\s_.\-]+', '', Path(name).stem.lower())


def nearby_images(fbx, limit=20000):
    """PNG/JPEG files around an FBX, nearest first: its folder and two levels below, then two levels below the folder
    above (a download's textures/ beside source/). Gives up after `limit` entries (an FBX left in a big folder)."""
    found, seen = [], 0
    def walk(folder, depth, skip=None):
        nonlocal seen
        try:
            entries = sorted(os.scandir(folder), key=lambda e: (e.is_dir(), e.name.lower()))
        except OSError:
            return
        for entry in entries:
            seen += 1
            if seen > limit:
                return
            path = Path(entry.path)
            if entry.is_file() and path.suffix.lower() in STAGED:
                found.append(path)
            elif depth and entry.is_dir() and path != skip:
                walk(path, depth-1, skip)
    walk(fbx.parent, 2)
    walk(fbx.parent.parent, 2, fbx.parent)
    return found


def stage_textures(fbx, stage):
    """Copy the images an FBX names into `stage` under those names: FBX2glTF looks only beside the FBX (and in its
    working folder), so a download's textures/ folder, or names whose spaces became underscores, went missing."""
    fbx, names = Path(fbx), {}
    data = fbx.read_bytes()
    for m in IMAGE_NAME.finditer(data):
        raw = re.split(rb'[\\/:]', NAME_STOP.split(data[max(0, m.start()-1024):m.start()])[-1]+m.group())[-1]
        try:
            name = raw.decode('utf-8')
        except UnicodeDecodeError:
            name = raw.decode('latin-1')
        if Path(name).stem.strip():
            names.setdefault(name.lower(), name)
    if not names:
        return
    by_name, by_key = {}, {}
    for image in nearby_images(fbx):
        by_name.setdefault(image.name.lower(), image)
        by_key.setdefault(texture_key(image.name), image)
    for lower, name in names.items():
        image = by_name.get(lower) or by_key.get(texture_key(name))
        target = stage/(Path(name).stem+image.suffix.lower()) if image else None
        if target and not target.exists():
            try:
                shutil.copy2(image, target)
            except OSError:
                pass


def convert_file(source, reference, destination, fbx_tool, profile=None, include_board=True, keep_source=False):
    source,reference,destination = Path(source).resolve(),Path(reference).resolve(),Path(destination).resolve()
    require(source.suffix.lower() in SUPPORTED, 'Only FBX, GLB, glTF and VRM models can be imported')
    require(source.stat().st_size <= 512*1024**2,'Source exceeds 512 MiB')
    require(not destination.exists(), 'Output folder already exists; choose another name')
    require(source != reference, 'Source and stock reference must be different files')
    destination.parent.mkdir(parents=True,exist_ok=True)
    # Publish the complete directory only after every conversion/validation succeeds.
    with tempfile.TemporaryDirectory(prefix='.mixamo-',dir=destination.parent) as temporary:
        temp = Path(temporary)
        normalized = source
        log = ''
        if source.suffix.lower()=='.gltf':
            normalized = temp/'source.glb'
            pack_gltf(source, normalized)
        if source.suffix.lower()=='.fbx':
            require(Path(fbx_tool).is_file(),'FBX2glTF.exe is missing; run the converter setup')
            normalized = temp/'source.glb'
            # FBX2glTF also looks in its working folder: the stage holds the textures found near the FBX.
            stage = temp/'textures'
            stage.mkdir()
            stage_textures(source, stage)
            proc = subprocess.run([str(fbx_tool),'--binary','--input',str(source),'--output',str(temp/'source'),
                                   '--fbx-temp-dir',str(temp),'--compute-normals','missing','--pbr-metallic-roughness'],
                                  cwd=stage,capture_output=True,text=True,timeout=180,
                                  creationflags=getattr(subprocess,'CREATE_NO_WINDOW',0))
            log = proc.stdout+'\n'+proc.stderr
            require(proc.returncode==0 and normalized.is_file(),'FBX conversion failed: '+log[-2000:])
        publish = temp/'publish'
        publish.mkdir()
        report = convert_glb(normalized,reference,publish/'character.glb',profile,include_board)
        if keep_source:
            import shutil
            shutil.copy2(normalized,publish/'source.glb')
        report['original_source_sha256'] = sha(source)
        report['fbx_conversion_log'] = log
        report['output_sha256'] = sha(publish/'character.glb')
        (publish/'report.json').write_text(json.dumps(report,indent=2),encoding='utf-8')
        (publish/'README.txt').write_text('character.glb is a stock-rig appearance asset.\n'
            'Original source and installed assets were not modified.\n'
            'This converter does not install the character or add a menu importer.\n'
            'Inspect report.json. Gameplay/visual validation is still required.\n',encoding='utf-8')
        publish.rename(destination)
    return destination/'character.glb'
