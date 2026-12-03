import json
import tempfile
import unittest
from pathlib import Path
import numpy as np
from PIL import Image
from test_converter import fixture
from converter import MAP, create_profile
from library_import import import_model

class LibraryTests(unittest.TestCase):
    def test_publish_preview_deduplicate_and_failed_import(self):
        with tempfile.TemporaryDirectory() as temp:
            root=Path(temp); ref=root/'ref.glb'; src=root/'model.glb'; library=root/'library'
            fixture(ref,False); fixture(src,True,.01)
            profile=create_profile(src,ref)
            identity=import_model(src,ref,library,None,profile)
            entry=library/'entries'/identity
            self.assertTrue((entry/'source.glb').is_file())
            self.assertEqual(json.loads((entry/'manifest.json').read_text())['name'],'model')
            with Image.open(entry/'preview.png') as preview:
                self.assertEqual(preview.size,(256,320))
                self.assertGreater(len(np.unique(np.asarray(preview).reshape(-1,3),axis=0)),1)
            self.assertEqual(import_model(src,ref,library,None,profile),identity)
            bad=root/'bad.glb';bad.write_bytes(b'broken')
            with self.assertRaises(Exception):import_model(bad,ref,library,None,profile)
            self.assertEqual(len(list((library/'entries').iterdir())),1)
            converted=import_model(entry/'character.glb',ref,library,None,profile)
            self.assertTrue((library/'entries'/converted/'preview.png').is_file())


import io
import struct
import zlib
from types import SimpleNamespace
from glb import Document, Writer
from converter import validate_output
from test_converter import vrm_fixture
from library_import import online_copy, refresh_online, run, MAX_ONLINE


def textured(path, side):
    """The Mixamo fixture with one side x side base-colour texture on its material."""
    fixture(path,True,.01)
    d=Document(path);w=Writer();w.doc=d.doc;w.data=bytearray(d.data)
    png=io.BytesIO();Image.new('RGB',(side,side),(200,40,40)).save(png,'PNG')
    w.doc['images']=[{'bufferView':w.view(png.getvalue()),'mimeType':'image/png'}]
    w.doc['textures']=[{'source':0}]
    w.doc['materials']=[{'pbrMetallicRoughness':{'baseColorTexture':{'index':0}}}]
    w.doc['meshes'][0]['primitives'][0]['material']=0
    w.save(path)


def gltf_from(glb, folder):
    """A .gltf with its buffer in a separate .bin, as Blender's 'glTF Separate' export writes it."""
    d=Document(glb);folder.mkdir()
    (folder/'body.bin').write_bytes(d.data)
    d.doc['buffers']=[{'byteLength':len(d.data),'uri':'body.bin'}]
    (folder/'body.gltf').write_text(json.dumps(d.doc))
    return folder/'body.gltf'


class ImportTests(unittest.TestCase):
    def setUp(self):
        self.tmp=tempfile.TemporaryDirectory();self.addCleanup(self.tmp.cleanup)
        self.root=Path(self.tmp.name);self.ref=self.root/'ref.glb';self.library=self.root/'library'
        fixture(self.ref,False)

    def run_import(self, source, name=None, **extra):
        result=self.root/'result.json'
        args=SimpleNamespace(result=result,reference=self.ref,files=[source],profile=self.root/'none.json',
                             library_import=self.library,fbx_tool=None,name=name,refresh_online=None,**extra)
        run(args,self.root)
        return json.loads(result.read_text())

    def manifest(self, identity):
        return json.loads((self.library/'entries'/identity/'manifest.json').read_text())

    def test_import_uses_the_given_name(self):
        src=self.root/'model.glb';fixture(src,True,.01)
        result=self.run_import(src,'  Big Steve  ')
        self.assertEqual(result['status'],'ready')
        self.assertEqual(self.manifest(result['id'])['name'],'Big Steve')

    def test_online_copy_caps_textures_at_1024_and_validates(self):
        src=self.root/'model.glb';textured(src,2048)
        result=self.run_import(src)
        entry=self.library/'entries'/result['id']
        online=Document(entry/'online.glb')
        data,_=online.image(0)
        with Image.open(io.BytesIO(data)) as image:
            self.assertEqual(image.size,(1024,1024))
        validate_output(entry/'online.glb',self.ref)
        self.assertTrue(result['online'])
        self.assertEqual(self.manifest(result['id'])['online_bytes'],(entry/'online.glb').stat().st_size)

    def test_refresh_online_fills_old_entries_only(self):
        src=self.root/'model.glb';fixture(src,True,.01)
        identity=self.run_import(src)['id']
        entry=self.library/'entries'/identity
        (entry/'online.glb').unlink()
        second=self.library/'entries'/'second';second.mkdir()
        (second/'online.glb').write_bytes(b'keep')
        (second/'character.glb').write_bytes((entry/'character.glb').read_bytes())
        refresh_online(self.library,self.ref)
        self.assertTrue((entry/'online.glb').is_file())
        self.assertEqual((second/'online.glb').read_bytes(),b'keep')

    def test_errors_are_one_plain_sentence(self):
        bare=self.root/'statue.glb';fixture(bare,False,.01,namer=lambda k:'part'+str(len(k)))
        result=self.run_import(bare)
        self.assertEqual((result['status'],result['code']),('error','no-skeleton'))
        self.assertIn('Mixamo or AccuRIG',result['message'])
        text=self.root/'notes.txt';text.write_text('hello')
        result=self.run_import(text)
        self.assertEqual(result['code'],'unsupported-file')
        broken=self.root/'broken.glb';broken.write_bytes(b'broken')
        self.assertEqual(self.run_import(broken)['code'],'broken-file')
        for code in ('no-skeleton','unsupported-file','broken-file'):
            pass
        for r in (result,):
            self.assertNotIn('\n',r['message'])

    def test_gltf_and_vrm_inputs_import(self):
        glb=self.root/'body.glb';fixture(glb,True,.01)
        self.assertEqual(self.run_import(gltf_from(glb,self.root/'export'))['status'],'ready')
        vrm=self.root/'avatar.vrm';vrm_fixture(vrm,1)
        self.assertEqual(self.run_import(vrm)['status'],'ready')

    def test_an_fbx_that_cannot_be_parsed_is_a_broken_file(self):
        from glb import ConversionError
        from library_import import classify
        error=ConversionError('FBX conversion failed: \nERROR:: Failed to parse FBX: C:\\models\\invalid.fbx\n')
        self.assertEqual(classify(error),('broken-file',"This model file couldn't be read."))

    def test_gltf_files_outside_their_folder_are_refused(self):
        glb=self.root/'body.glb';fixture(glb,True,.01)
        gltf=gltf_from(glb,self.root/'export')
        doc=json.loads(gltf.read_text());doc['buffers'][0]['uri']='../ref.glb';gltf.write_text(json.dumps(doc))
        self.assertEqual(self.run_import(gltf)['code'],'broken-file')

    def dense(self, path, rings=60, sides=30):
        """The Mixamo fixture with a dense textured torus (rings x sides x 2 triangles, UV seams) on its spine."""
        fixture(path,True,.01)
        d=Document(path);w=Writer();w.doc=d.doc;w.data=bytearray(d.data)
        i,j=np.meshgrid(np.arange(rings+1),np.arange(sides+1),indexing='ij')
        # The last row and column sit exactly on the first (a UV seam): positions wrap, UVs don't.
        a,b=2*np.pi*(i.ravel()%rings)/rings,2*np.pi*(j.ravel()%sides)/sides
        ring=np.stack([(.2+.05*np.cos(b))*np.cos(a),(.2+.05*np.cos(b))*np.sin(a),.05*np.sin(b)],1)
        normal=np.stack([np.cos(b)*np.cos(a),np.cos(b)*np.sin(a),np.sin(b)],1)
        at=lambda i,j:i*(sides+1)+j
        I,J=np.meshgrid(np.arange(rings),np.arange(sides),indexing='ij');I,J=I.ravel(),J.ravel()
        faces=np.concatenate([np.stack([at(I,J),at(I+1,J),at(I+1,J+1)],1),np.stack([at(I,J),at(I+1,J+1),at(I,J+1)],1)])
        count=len(ring)
        spine=list(MAP).index('spine')
        png=io.BytesIO();Image.new('RGB',(64,64),(40,200,40)).save(png,'PNG')
        w.doc['images']=[{'bufferView':w.view(png.getvalue()),'mimeType':'image/png'}]
        w.doc['textures']=[{'source':0}]
        w.doc['materials']=[{'pbrMetallicRoughness':{'baseColorTexture':{'index':0}}}]
        attrs={'POSITION':w.accessor(ring*.01+d.worlds[spine][:3,3],'VEC3'),'NORMAL':w.accessor(normal,'VEC3'),
               'TEXCOORD_0':w.accessor(np.stack([i.ravel()/rings,j.ravel()/sides],1),'VEC2'),
               'JOINTS_0':w.accessor(np.tile([spine,0,0,0],(count,1)),'VEC4',5123),
               'WEIGHTS_0':w.accessor(np.tile([1.,0,0,0],(count,1)),'VEC4')}
        w.doc['meshes'][0]['primitives'].append({'attributes':attrs,'indices':w.accessor(faces.ravel(),'SCALAR',5125),'material':0})
        w.save(path)

    def triangles(self, path):
        doc=Document(path)
        return sum(doc.accessor(p['indices']).size//3 for m in doc.doc['meshes'] for p in m['primitives'])

    def test_a_model_over_the_triangle_budget_gets_a_lighter_online_copy(self):
        """User 11-07: any vertex count imports; others download a copy of at most ONLINE_TRIANGLES."""
        import library_import
        src=self.root/'model.glb';self.dense(src)
        old=library_import.ONLINE_TRIANGLES;library_import.ONLINE_TRIANGLES=1000
        try:result=self.run_import(src)
        finally:library_import.ONLINE_TRIANGLES=old
        entry=self.library/'entries'/result['id']
        self.assertTrue(result['online'])
        self.assertGreater(self.triangles(entry/'character.glb'),3600,'you keep every triangle')
        self.assertLessEqual(self.triangles(entry/'online.glb'),1000)
        validate_output(entry/'online.glb',self.ref)
        def rows(path):
            doc=Document(path)
            p=next(p['attributes'] for m in doc.doc['meshes'] for p in m['primitives'] if 'TEXCOORD_0' in p['attributes'])
            return set(map(tuple,np.round(np.hstack([doc.accessor(p[k]) for k in ('POSITION','TEXCOORD_0','WEIGHTS_0')]),6)))
        self.assertTrue(rows(entry/'online.glb')<=rows(entry/'character.glb'),'every vertex others get is one of yours')
        with Image.open(entry/'preview.png') as preview:
            rgb=np.asarray(preview.convert('RGB')).reshape(-1,3).astype(int)
        self.assertTrue(((rgb[:,1]>rgb[:,0]+40)&(rgb[:,1]>rgb[:,2]+40)).any(),'the dense green part shows in the preview')

    def test_a_model_too_heavy_to_send_gets_lighter_until_it_fits(self):
        import library_import,shutil
        src=self.root/'model.glb';self.dense(src,120,60)
        first=self.library/'entries'/self.run_import(src)['id']
        limit=len(zlib.compress((first/'online.glb').read_bytes(),6))//3
        shutil.rmtree(first)
        old=library_import.MAX_ONLINE;library_import.MAX_ONLINE=limit
        try:result=self.run_import(src)
        finally:library_import.MAX_ONLINE=old
        entry=self.library/'entries'/result['id']
        self.assertTrue(result['online'])
        self.assertLessEqual(len(zlib.compress((entry/'online.glb').read_bytes(),6)),limit)
        self.assertLess(self.triangles(entry/'online.glb'),self.triangles(entry/'character.glb'))

    def test_the_online_copy_has_the_shape_other_players_accept(self):
        """appearance.rs validate_glb (11-07): one mesh node, primitives merged by material, no unused images, and
        textures within ONLINE_PIXELS."""
        from library_import import online_copy,online_cost,ONLINE_PIXELS
        src=self.root/'model.glb';textured(src,1024)
        d=Document(src);w=Writer();w.doc=d.doc;w.data=bytearray(d.data)
        png=io.BytesIO();Image.new('RGB',(1024,1024),(1,2,3)).save(png,'PNG')
        for _ in range(12):
            w.doc['images'].append({'bufferView':w.view(png.getvalue()),'mimeType':'image/png'})
            w.doc['textures'].append({'source':len(w.doc['images'])-1})
            w.doc['materials'].append({'pbrMetallicRoughness':{'baseColorTexture':{'index':len(w.doc['textures'])-1}}})
        w.doc['images'].append({'bufferView':w.view(png.getvalue()),'mimeType':'image/png'})
        p=w.doc['meshes'][0]['primitives'][0]
        w.doc['meshes'][0]['primitives']=[p,dict(p)]+[dict(p,material=m) for m in range(1,13)]
        w.save(src)
        online=self.root/'online.glb'
        online_copy(src,online)
        doc=Document(online)
        self.assertEqual(sum('mesh' in n for n in doc.doc['nodes']),1)
        self.assertEqual(len(doc.doc['meshes'][0]['primitives']),13,'the two of one material are one')
        self.assertEqual(len(doc.doc['images']),13,'the image nothing uses is gone')
        self.assertLessEqual(online_cost(online)[0],ONLINE_PIXELS)

    def maps(self, path, materials, slots):
        """The Mixamo fixture with `materials` materials, each with its own 64 px image in every slot of `slots`."""
        fixture(path,True,.01)
        d=Document(path);w=Writer();w.doc=d.doc;w.data=bytearray(d.data)
        w.doc['images'],w.doc['textures'],w.doc['materials']=[],[],[]
        for m in range(materials):
            material={'pbrMetallicRoughness':{}}
            for slot in slots:
                png=io.BytesIO();Image.new('RGB',(64,64),(m,len(slot),9)).save(png,'PNG')
                w.doc['images'].append({'bufferView':w.view(png.getvalue()),'mimeType':'image/png'})
                w.doc['textures'].append({'source':len(w.doc['images'])-1})
                where=material['pbrMetallicRoughness'] if slot in ('baseColorTexture','metallicRoughnessTexture') else material
                where[slot]={'index':len(w.doc['textures'])-1}
            w.doc['materials'].append(material)
        p=w.doc['meshes'][0]['primitives'][0]
        w.doc['meshes'][0]['primitives']=[dict(p,material=m) for m in range(materials)]
        w.save(path)

    def test_extra_maps_go_before_the_32_images_others_accept(self):
        """Review 11-07: other players' games take 32 images; occlusion, emission, metal and normal maps go (in that
        order) before any base colour."""
        from library_import import online_copy
        src=self.root/'model.glb'
        self.maps(src,12,('baseColorTexture','normalTexture','metallicRoughnessTexture','occlusionTexture'))
        online=self.root/'online.glb'
        self.assertTrue(online_copy(src,online))
        doc=Document(online)
        self.assertLessEqual(len(doc.doc['images']),32)
        for m in doc.doc['materials']:
            self.assertIn('baseColorTexture',m['pbrMetallicRoughness'])
            self.assertNotIn('occlusionTexture',m)
            self.assertNotIn('metallicRoughnessTexture',m['pbrMetallicRoughness'])
            self.assertEqual(m['pbrMetallicRoughness']['metallicFactor'],0,'no metal map: not all metal')

    def test_more_base_colour_maps_than_others_accept_stays_offline(self):
        from library_import import online_copy
        src=self.root/'model.glb';self.maps(src,40,('baseColorTexture',))
        self.assertFalse(online_copy(src,self.root/'online.glb'))

    def test_a_16_bit_png_goes_online_as_8_bit(self):
        """Review 11-07: other players' games refuse 16-bit textures."""
        from library_import import online_copy
        src=self.root/'model.glb';textured(src,64)
        d=Document(src);w=Writer();w.doc=d.doc;w.data=bytearray(d.data)
        png=io.BytesIO();Image.fromarray(np.full((64,64),40000,np.uint16)).save(png,'PNG')
        self.assertEqual(png.getvalue()[24],16,'a 16-bit fixture')
        w.doc['images']=[{'bufferView':w.view(png.getvalue()),'mimeType':'image/png'}]
        w.save(src)
        online=self.root/'online.glb'
        online_copy(src,online)
        data,_=Document(online).image(0)
        self.assertTrue(data[:2]==b'\xff\xd8' or (data[:8]==b'\x89PNG\r\n\x1a\n' and data[24]==8),'8 bits a channel')
        with Image.open(io.BytesIO(data)) as picture:
            self.assertEqual(picture.convert('L').getpixel((0,0)),40000>>8,'scaled, not clipped to white')

    def test_refresh_redoes_online_copies_made_before_their_limits(self):
        src=self.root/'model.glb';fixture(src,True,.01)
        identity=self.run_import(src)['id']
        entry=self.library/'entries'/identity
        manifest=json.loads((entry/'manifest.json').read_text());manifest.pop('online_version',None)
        (entry/'manifest.json').write_text(json.dumps(manifest))
        (entry/'online.glb').write_bytes((entry/'character.glb').read_bytes()+b'')
        stamp=(entry/'online.glb').stat().st_mtime_ns
        import time;time.sleep(.05)
        refresh_online(self.library,self.ref)
        self.assertNotEqual((entry/'online.glb').stat().st_mtime_ns,stamp)
        self.assertEqual(json.loads((entry/'manifest.json').read_text())['online_version'],2)

    def test_too_big_online_still_imports(self):
        src=self.root/'model.glb';fixture(src,True,.01)
        import library_import
        old=library_import.MAX_ONLINE;library_import.MAX_ONLINE=10
        try:result=self.run_import(src)
        finally:library_import.MAX_ONLINE=old
        self.assertEqual((result['status'],result['online']),('ready',False))

if __name__=='__main__':unittest.main()
