"""Procedural fixtures only: no stock or other copyrighted meshes."""
import json
import tempfile
import types
import unittest
from pathlib import Path

import numpy as np

from converter import MAP, convert_file, convert_glb, create_profile, reference_rig, stage_textures
from glb import ConversionError, Document, Writer


def fixture(path, mixamo, scale=1, bad_weights=False, morph=False, namer=None, apose=False, extra=()):
    positions = {'hips':(0,1,0),'spine':(0,1.15,0),'spine1':(0,1.3,0),
                 'spine2':(0,1.45,0),'neck':(0,1.6,0),'head':(0,1.8,0)}
    for s,sign in [('left',1),('right',-1)]:
        for part,p in {'shoulder':(.1,1.5,0),'arm':(.2,1.5,0),'forearm':(.45,1.5,0),
                       'hand':(.7,1.5,0),'upleg':(.1,.95,0),'leg':(.1,.5,0),
                       'foot':(.1,.08,0),'toebase':(.1,.03,.15)}.items():
            positions[s+part]=(p[0]*sign,p[1],p[2])
    keys = list(MAP)
    rotations={}
    if apose:
        # Arms hang 45 degrees down from the shoulder, and their bone frames turn with them (a real A-pose export).
        for s,sign in [('left',1),('right',-1)]:
            pivot=np.asarray(positions[s+'arm']);a=-sign*np.pi/4
            r=np.array([[np.cos(a),-np.sin(a),0],[np.sin(a),np.cos(a),0],[0,0,1]])
            for part in ('arm','forearm','hand'):
                positions[s+part]=tuple(pivot+r@(np.asarray(positions[s+part])-pivot))
                rotations[s+part]=r
    worlds=[]
    w=Writer()
    nodes=[]
    inverses=[]
    verts=[]
    joint_weights=[]
    joint_indices=[]
    for i,k in enumerate(keys):
        p=np.asarray(positions[k])*scale
        name=namer(k) if namer else ('mixamorig:'+k if mixamo else MAP[k])
        nodes.append({'name':name,'translation':p.tolist()})
        if i:
            nodes[-1]['translation']=(p-np.asarray(positions['hips'])*scale).tolist()
        r=rotations.get(k,np.eye(3))
        if k in rotations:
            c=np.sqrt(1+np.trace(r))/2  # quaternion of a rotation about z
            nodes[-1]['rotation']=[0,0,(r[1,0]-r[0,1])/(4*c),c]
        world=np.eye(4);world[:3,:3]=r;world[:3,3]=p
        worlds.append(world)
        inverses.append(np.linalg.inv(world).T.ravel())
        for v in [(0,0,0),(.015,0,0),(0,.015,0)]:
            verts.append(p+r@np.asarray(v)*scale)
            joint_indices.append([i,0,0,0])
            joint_weights.append([1,0,0,0])
    nodes[0]['children']=list(range(1,len(nodes)))
    for name,parent in extra:
        # Additional unweighted bones (twists, duplicates) sitting on an existing one.
        nodes.append({'name':name})
        nodes[keys.index(parent)].setdefault('children',[]).append(len(nodes)-1)
        inverses.append(np.linalg.inv(worlds[keys.index(parent)]).T.ravel())
    if mixamo:
        # Extra weighted finger is not present in the destination rig.
        hand=keys.index('lefthand');finger=len(nodes)
        nodes.append({'name':'mixamorig:LeftHandIndex1','translation':[.02*scale,0,0]})
        nodes[hand]['children']=[finger]
        m=np.eye(4);m[:3,3]=-(np.asarray(positions['lefthand'])+np.array([.02,0,0]))*scale
        inverses.append(m.T.ravel())
        for i in range(hand*3,hand*3+3):
            joint_indices[i]=[finger,hand,0,0];joint_weights[i]=[.7,.3,0,0]
    if bad_weights:
        joint_indices[0][0]=999
    attrs={'POSITION':w.accessor(verts,'VEC3'),
           'NORMAL':w.accessor([[0,0,1]]*len(verts),'VEC3'),
           'JOINTS_0':w.accessor(joint_indices,'VEC4',5123),
           'WEIGHTS_0':w.accessor(joint_weights,'VEC4')}
    primitive={'attributes':attrs,'indices':w.accessor(np.arange(len(verts)),'SCALAR',5125)}
    if morph:
        primitive['targets']=[{'POSITION':attrs['POSITION']}]
    skin={'joints':list(range(len(nodes))),'inverseBindMatrices':w.accessor(inverses,'MAT4')}
    nodes.append({'name':'body','mesh':0,'skin':0})
    w.doc.update(nodes=nodes,skins=[skin],meshes=[{'primitives':[primitive]}],
                 scenes=[{'nodes':[0,len(nodes)-1]}],scene=0)
    w.save(path)


class ConversionTests(unittest.TestCase):
    def setUp(self):
        self.tmp=tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root=Path(self.tmp.name)
        self.ref=self.root/'stock.glb';self.src=self.root/'mixamo.glb';self.out=self.root/'out.glb'
        fixture(self.ref,False)
        fixture(self.src,True,.01)

    def test_a_model_over_a_million_vertices_converts(self):
        """User 11-07: no vertex limit (other players get a lighter online copy instead)."""
        d=Document(self.src);w=Writer();w.doc=d.doc;w.data=bytearray(d.data)
        count=1_000_002
        positions=d.worlds[0][:3,3]+np.random.default_rng(1).normal(0,.001,(count,3))
        attrs={'POSITION':w.accessor(positions,'VEC3'),'NORMAL':w.accessor(np.tile([0,0,1.],(count,1)),'VEC3'),
               'JOINTS_0':w.accessor(np.zeros((count,4)),'VEC4',5123),'WEIGHTS_0':w.accessor(np.tile([1.,0,0,0],(count,1)),'VEC4')}
        # 6,000,012 corners: past the old 6M accessor cap too.
        w.doc['meshes'][0]['primitives'].append({'attributes':attrs,'indices':w.accessor(np.tile(np.arange(count),6),'SCALAR',5125)})
        w.save(self.src)
        report=convert_glb(self.src,self.ref,self.out,None,False)
        self.assertGreater(report['vertices'],1_000_000)
        self.assertEqual(Document(self.out).accessor(Document(self.out).doc['meshes'][0]['primitives'][1]['indices']).size,6_000_012)

    def test_calibrated_roundtrip_scale_weights_and_runtime_pose(self):
        profile=create_profile(self.src,self.ref)
        report=convert_glb(self.src,self.ref,self.out,profile,False)
        src,ref=Document(self.out),Document(self.ref)
        p=src.doc['meshes'][0]['primitives'][0]
        r=ref.doc['meshes'][0]['primitives'][0]
        got=src.accessor(p['attributes']['POSITION'])
        expected=ref.accessor(r['attributes']['POSITION'])
        np.testing.assert_allclose(got,expected,atol=2e-6)
        _,names,inverse=reference_rig(src)
        hand=names.index('LEFTHAND')
        js=src.accessor(p['attributes']['JOINTS_0']).astype(int)
        ws=src.accessor(p['attributes']['WEIGHTS_0'])
        np.testing.assert_allclose(ws.sum(1),1,atol=1e-6)
        for i in range(hand*3,hand*3+3):
            self.assertEqual(js[i,0],hand)
            self.assertAlmostEqual(ws[i,0],1)
        # Simulate a translated stock hand: its vertices move exactly 20 cm,
        # while an unrelated head vertex stays put. No engine/game is run.
        globals=np.linalg.inv(inverse)
        globals[hand,0,3]+=.2
        skin_mats=globals@inverse
        hv=np.column_stack([got,np.ones(len(got))])
        deformed=np.einsum('vi,vijk,vk->vj',ws,skin_mats[js],hv)[:,:3]
        expected_pose=got.copy();expected_pose[hand*3:hand*3+3,0]+=.2
        np.testing.assert_allclose(deformed,expected_pose,atol=2e-6)
        self.assertIn('mixamorig:LeftHandIndex1',report['collapsed_bones'])

    def test_generic_fit_and_no_imported_bones(self):
        report=convert_glb(self.src,self.ref,self.out,None,False)
        self.assertFalse(report['calibrated'])
        names=[n.get('name','') for n in Document(self.out).doc['nodes']]
        self.assertFalse(any('mixamorig' in n for n in names))
        got,ref=Document(self.out),Document(self.ref)
        p=got.doc['meshes'][0]['primitives'][0]['attributes']['POSITION']
        r=ref.doc['meshes'][0]['primitives'][0]['attributes']['POSITION']
        np.testing.assert_allclose(got.accessor(p),ref.accessor(r),atol=2e-6)

    def test_rotated_translated_rescaled_scene_uses_same_calibration(self):
        profile=create_profile(self.src,self.ref)
        d=Document(self.src);w=Writer();w.doc=d.doc;w.data=bytearray(d.data)
        root=len(w.doc['nodes'])
        w.doc['nodes'].append({'name':'export_axes','children':[0,root-1],
                              'rotation':[0,2**-.5,0,2**-.5],
                              'scale':[3,3,3],'translation':[8,2,-3]})
        w.doc['scenes'][0]['nodes']=[root];w.save(self.src)
        convert_glb(self.src,self.ref,self.out,profile,False)
        got,ref=Document(self.out),Document(self.ref)
        p=got.doc['meshes'][0]['primitives'][0]['attributes']['POSITION']
        r=ref.doc['meshes'][0]['primitives'][0]['attributes']['POSITION']
        np.testing.assert_allclose(got.accessor(p),ref.accessor(r),atol=2e-6)

    def test_bad_joint_fails_transaction_without_mutating_source(self):
        fixture(self.src,True,.01,bad_weights=True)
        before=self.src.read_bytes();ref_before=self.ref.read_bytes()
        with self.assertRaisesRegex(ConversionError,'joint index'):
            convert_file(self.src,self.ref,self.root/'result','unused')
        self.assertFalse((self.root/'result').exists())
        self.assertEqual(self.src.read_bytes(),before)
        self.assertEqual(self.ref.read_bytes(),ref_before)
        self.assertFalse(list(self.root.glob('.mixamo-*')))

    def test_existing_output_never_overwritten(self):
        destination=self.root/'result';destination.mkdir()
        (destination/'keep').write_text('keep')
        with self.assertRaisesRegex(ConversionError,'already exists'):
            convert_file(self.src,self.ref,destination,'unused')
        self.assertEqual((destination/'keep').read_text(),'keep')

    def test_profile_identity_mismatch(self):
        profile=create_profile(self.src,self.ref)
        profile['reference_sha256']='wrong'
        with self.assertRaisesRegex(ConversionError,'another stock reference'):
            convert_glb(self.src,self.ref,self.out,profile,False)

    def test_morph_rejected_explicitly(self):
        fixture(self.src,True,.01,morph=True)
        with self.assertRaisesRegex(ConversionError,'Blendshapes'):
            convert_glb(self.src,self.ref,self.out,None,False)

    def test_truncated_glb_rejected(self):
        self.src.write_bytes(self.src.read_bytes()[:-20])
        with self.assertRaisesRegex(ConversionError,'header'):
            Document(self.src)

    def test_missing_bone_rejected(self):
        d=Document(self.src);w=Writer();w.doc=d.doc;w.data=bytearray(d.data)
        w.doc['nodes'][list(MAP).index('leftforearm')]['name']='wrong';w.save(self.src)
        with self.assertRaisesRegex(ConversionError,'missing'):
            convert_glb(self.src,self.ref,self.out,None,False)


RIGS={
    'accurig':{'hips':'CC_Base_Hip','spine':'CC_Base_Waist','spine1':'CC_Base_Spine01','spine2':'CC_Base_Spine02',
               'neck':'CC_Base_NeckTwist01','head':'CC_Base_Head','shoulder':'CC_Base_{S}_Clavicle',
               'arm':'CC_Base_{S}_Upperarm','forearm':'CC_Base_{S}_Forearm','hand':'CC_Base_{S}_Hand',
               'upleg':'CC_Base_{S}_Thigh','leg':'CC_Base_{S}_Calf','foot':'CC_Base_{S}_Foot','toebase':'CC_Base_{S}_ToeBase'},
    'unreal':{'hips':'pelvis','spine':'spine_01','spine1':'spine_02','spine2':'spine_03','neck':'neck_01','head':'head',
              'shoulder':'clavicle_{s}','arm':'upperarm_{s}','forearm':'lowerarm_{s}','hand':'hand_{s}',
              'upleg':'thigh_{s}','leg':'calf_{s}','foot':'foot_{s}','toebase':'ball_{s}'},
    'vrchat':{'hips':'Hips','spine':'Spine','spine1':'Chest','spine2':'Upper Chest','neck':'Neck','head':'Head',
              'shoulder':'{Side} shoulder','arm':'{Side} arm','forearm':'{Side} elbow','hand':'{Side} wrist',
              'upleg':'{Side} leg','leg':'{Side} knee','foot':'{Side} ankle','toebase':'{Side} toe'},
    'unity':{'hips':'Hips','spine':'Spine','spine1':'Chest','spine2':'UpperChest','neck':'Neck','head':'Head',
             'shoulder':'{Side}Shoulder','arm':'{Side}UpperArm','forearm':'{Side}LowerArm','hand':'{Side}Hand',
             'upleg':'{Side}UpperLeg','leg':'{Side}LowerLeg','foot':'{Side}Foot','toebase':'{Side}Toes'},
    'rigify':{'hips':'DEF-spine','spine':'DEF-spine.001','spine1':'DEF-spine.002','spine2':'DEF-spine.003',
              'neck':'DEF-spine.004','head':'DEF-spine.006','shoulder':'DEF-shoulder.{S}','arm':'DEF-upper_arm.{S}',
              'forearm':'DEF-forearm.{S}','hand':'DEF-hand.{S}','upleg':'DEF-thigh.{S}','leg':'DEF-shin.{S}',
              'foot':'DEF-foot.{S}','toebase':'DEF-toe.{S}'},
    'biped':{'hips':'Bip01 Pelvis','spine':'Bip01 Spine','spine1':'Bip01 Spine1','spine2':'Bip01 Spine2',
             'neck':'Bip01 Neck','head':'Bip01 Head','shoulder':'Bip01 {S} Clavicle','arm':'Bip01 {S} UpperArm',
             'forearm':'Bip01 {S} Forearm','hand':'Bip01 {S} Hand','upleg':'Bip01 {S} Thigh','leg':'Bip01 {S} Calf',
             'foot':'Bip01 {S} Foot','toebase':'Bip01 {S} Toe0'},
}


def namer_for(rig):
    table=RIGS[rig]
    def name(k):
        side=next((s for s in ('left','right') if k.startswith(s)),None)
        part=table[k[len(side):] if side else k]
        if side:
            part=part.format(S=side[0].upper(),s=side[0],Side=side.capitalize())
        return part
    return name


def vrm_fixture(path, version):
    """Bones named nonsense; only the VRM humanoid extension says what they are."""
    fixture(path,False,.01,namer=lambda k:'bone_'+k[::-1])
    d=Document(path);w=Writer();w.doc=d.doc;w.data=bytearray(d.data)
    vrm={'hips':'hips','spine':'spine','spine1':'chest','spine2':'upperChest','neck':'neck','head':'head'}
    for s in ('left','right'):
        for ours,theirs in {'shoulder':'Shoulder','arm':'UpperArm','forearm':'LowerArm','hand':'Hand',
                            'upleg':'UpperLeg','leg':'LowerLeg','foot':'Foot','toebase':'Toes'}.items():
            vrm[s+ours]=s+theirs
    index={n['name']:i for i,n in enumerate(w.doc['nodes'])}
    bones={theirs:index['bone_'+ours[::-1]] for ours,theirs in vrm.items()}
    if version==0:
        w.doc['extensions']={'VRM':{'humanoid':{'humanBones':[{'bone':b,'node':n} for b,n in bones.items()]}}}
    else:
        w.doc['extensions']={'VRMC_vrm':{'humanoid':{'humanBones':{b:{'node':n} for b,n in bones.items()}}}}
    w.save(path)


class SkeletonTests(unittest.TestCase):
    """Each common rig converts exactly as the same body with Mixamo names does."""
    def setUp(self):
        self.tmp=tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root=Path(self.tmp.name)
        self.ref=self.root/'stock.glb'
        fixture(self.ref,False)
        mixamo=self.root/'mixamo.glb';fixture(mixamo,True,.01)
        self.expected=self.positions(mixamo)

    def positions(self, source, profile=None):
        out=self.root/(source.stem+'-out.glb')
        convert_glb(source,self.ref,out,profile,False)
        d=Document(out)
        return d.accessor(d.doc['meshes'][0]['primitives'][0]['attributes']['POSITION'])

    def check(self, source, got=None):
        got=self.positions(source) if got is None else got
        # The Mixamo fixture's left-hand vertices also lean on its extra finger; compare the rest exactly.
        hand=list(MAP).index('lefthand')*3
        keep=[i for i in range(len(MAP)*3) if not hand<=i<hand+3]
        np.testing.assert_allclose(got[keep],self.expected[keep],atol=2e-6)

    def test_each_common_rig_converts_like_mixamo(self):
        for rig in RIGS:
            with self.subTest(rig=rig):
                src=self.root/(rig+'.glb');fixture(src,False,.01,namer=namer_for(rig))
                self.check(src)

    def test_vrm_humanoid_bones_win_over_names(self):
        for version in (0,1):
            with self.subTest(version=version):
                src=self.root/f'vrm{version}.glb';vrm_fixture(src,version)
                self.check(src)

    def test_twist_and_duplicate_neck_bones_collapse_to_the_topmost(self):
        src=self.root/'cc.glb'
        fixture(src,False,.01,namer=namer_for('accurig'),
                extra=[('CC_Base_NeckTwist02','neck'),('CC_Base_L_ForearmTwist01','leftforearm'),('CC_Base_Pelvis','hips')])
        self.check(src)

    def test_a_rig_with_two_spine_bones_converts(self):
        names=namer_for('vrchat')
        src=self.root/'short.glb'
        fixture(src,False,.01,namer=lambda k:'Spine Extra Thing' if k=='spine2' else names(k))
        self.positions(src)

    def test_a_pose_rig_converts_like_its_t_pose(self):
        for rig in ('accurig','unreal'):
            with self.subTest(rig=rig):
                src=self.root/(rig+'-a.glb');fixture(src,False,.01,namer=namer_for(rig),apose=True)
                self.check(src)

    def test_a_calibration_profile_is_not_applied_to_other_rigs(self):
        profile=create_profile(self.root/'mixamo.glb',self.ref)
        src=self.root/'ue.glb';fixture(src,False,.01,namer=namer_for('unreal'),apose=True)
        self.check(src,self.positions(src,profile))

    def test_missing_required_bone_is_rejected_not_guessed(self):
        names=namer_for('unreal')
        src=self.root/'nofore.glb';fixture(src,False,.01,namer=lambda k:'gizmo' if k=='leftforearm' else names(k))
        with self.assertRaisesRegex(ConversionError,'missing'):
            self.positions(src)

    def test_ambiguous_names_are_rejected(self):
        names=namer_for('unreal')
        src=self.root/'twoheads.glb'
        fixture(src,False,.01,namer=lambda k:'head' if k=='lefttoebase' else names(k))
        with self.assertRaisesRegex(ConversionError,'Ambiguous'):
            self.positions(src)


class MaterialTests(unittest.TestCase):
    def test_see_through_materials_become_cut_outs(self):
        # Spider-Man (user 11-05): an FBX marked its solid textures transparent, and the skater drew see-through.
        source=types.SimpleNamespace(doc={'materials':[{'name':'Body','alphaMode':'BLEND'},
                                                       {'name':'Hair','alphaMode':'MASK','alphaCutoff':0.3},{'name':'Lens'}]})
        w=Writer();w.materials_from(source)
        self.assertEqual([m.get('alphaMode') for m in w.doc['materials']],['MASK','MASK',None])
        self.assertEqual(w.doc['materials'][1]['alphaCutoff'],0.3,'a cut-out keeps its own cutoff')


class NearbyTextureTests(unittest.TestCase):
    def test_a_downloads_textures_folder_is_staged_under_the_names_the_fbx_uses(self):
        # A model site's download: source/Hero.fbx names Textures\... (and its author's own drive), the images sit in
        # textures/ beside source/, with the spaces in their names turned to underscores.
        with tempfile.TemporaryDirectory() as d:
            d=Path(d);(d/'source').mkdir();(d/'textures').mkdir();(d/'stage').mkdir()
            fbx=d/'source'/'Hero.fbx'
            fbx.write_bytes(b'Kaydara FBX Binary  \x00S\x26\x00\x00\x00Textures\\Hero_Lens 1_BaseColor.png'
                            b'\x00S\x12\x00\x00\x00D:\\art\\Hero_Body.PNG\x00')
            (d/'textures'/'Hero_Lens_1_BaseColor.png').write_bytes(b'lens')
            (d/'textures'/'hero_body.png').write_bytes(b'body')
            (d/'textures'/'Unrelated.png').write_bytes(b'other')
            stage_textures(fbx,d/'stage')
            self.assertEqual(sorted(p.name for p in (d/'stage').iterdir()),['Hero_Body.png','Hero_Lens 1_BaseColor.png'])
            self.assertEqual((d/'stage'/'Hero_Lens 1_BaseColor.png').read_bytes(),b'lens')

    def test_the_image_nearest_the_fbx_wins(self):
        with tempfile.TemporaryDirectory() as d:
            d=Path(d);(d/'pack'/'textures').mkdir(parents=True);(d/'other').mkdir();(d/'stage').mkdir()
            fbx=d/'pack'/'Hero.fbx'
            fbx.write_bytes(b'\x00S\x0c\x00\x00\x00Hero_Arm.png\x00')
            (d/'pack'/'textures'/'Hero_Arm.png').write_bytes(b'near')
            (d/'other'/'Hero_Arm.png').write_bytes(b'far')
            stage_textures(fbx,d/'stage')
            self.assertEqual((d/'stage'/'Hero_Arm.png').read_bytes(),b'near')


if __name__=='__main__':
    unittest.main()

