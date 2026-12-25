import struct, collections, json

LUMPS=["entities","shaders","planes","nodes","leafs","leaffaces","leafbrushes",
"models","brushes","brushsides","vertexes","meshverts","effects","faces",
"lightmaps","lightvols","visdata"]

class BSP:
    def __init__(self,path):
        d=open(path,'rb').read(); self.data=d
        ident,ver=struct.unpack_from('<4si',d,0)
        assert ident==b'IBSP', ident; self.version=ver
        self.lumps={}
        for i,name in enumerate(LUMPS):
            off,length=struct.unpack_from('<ii',d,8+i*8)
            self.lumps[name]=(off,length)
    def recs(self,name,fmt):
        off,length=self.lumps[name]; sz=struct.calcsize(fmt)
        return [struct.unpack_from(fmt,self.data,off+i*sz) for i in range(length//sz)]
    def shaders(self):
        out=[]
        for r in self.recs("shaders",'<64sii'):
            out.append((r[0].split(b'\0')[0].decode('latin1'),r[1],r[2]))
        return out
    def faces(self):
        # shader,effect,type,vertex,nv,meshvert,nmv,lm,lmstart2,lmsize2,lmorigin3,lmvecs6,normal3,size2
        return self.recs("faces",'<12i12f2i')
    def vertexes(self):
        return self.recs("vertexes",'<3f2f2f3f4B')
    def meshverts(self):
        return [r[0] for r in self.recs("meshverts",'<i')]
    def models(self):
        return self.recs("models",'<3f3f4i')
    def brushes(self):
        return self.recs("brushes",'<3i')
    def brushsides(self):
        return self.recs("brushsides",'<2i')
    def planes(self):
        return self.recs("planes",'<4f')

if __name__=="__main__":
    import sys
    for m in ["aggressor","oa_shouse","oa_ctf2"]:
        b=BSP(f"/home/hatch/workspace/your_files/bsp-topdown-poc/work/{m}.bsp")
        faces=b.faces(); sh=b.shaders()
        print(m,"ver",b.version,"lumps",{k:v[1] for k,v in b.lumps.items() if v[1]})
        print(" faces",len(faces),collections.Counter(f[2] for f in faces),
              "verts",len(b.vertexes()),"meshverts",len(b.meshverts()),
              "brushes",len(b.brushes()),"models",len(b.models()),"shaders",len(sh))
        print(" world model",b.models()[0])
        # shader flag census on faces
        c=collections.Counter()
        for f in faces:
            name,sf,cf=sh[f[0]]
            if sf&0x80:c['nodraw']+=1
            if sf&0x4:c['sky']+=1
            if sf&0x200:c['skip']+=1
            if sf&0x100:c['hint']+=1
        print(" face surf flags",dict(c))
        print(" sample shaders",[s[0] for s in sh[:12]])
