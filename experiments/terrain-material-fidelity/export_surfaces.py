"""Bake block-resolution material samples separately from the saved-span mesh."""
import gzip
import importlib.util
import json
import struct
import sys
from pathlib import Path

import numpy as np

src = Path(__file__).resolve().parents[1] / "native-terrain-engine/export_spans.py"
spec = importlib.util.spec_from_file_location("export_spans", src)
spans = importlib.util.module_from_spec(spec)
spec.loader.exec_module(spans)
DEPTH_SAMPLES = 16


def lod_spans(columns, covered, origin, size, step):
    result = []
    for i, column in enumerate(columns.reshape(-1, columns.shape[-1])):
        solid = np.flatnonzero(column)
        if not covered.flat[i] or not len(solid):
            result.append([])
            continue
        floor = max(0, int(solid[-1])-34)
        cuts = [floor] + (np.flatnonzero(np.diff(column[floor:]))+floor+1).tolist() + [len(column)]
        result.append([(a+spans.Y0,b+spans.Y0,int(column[a])-1)
                       for a,b in zip(cuts,cuts[1:]) if column[a]])
    return dict(origin=origin,size=size,step=step,columns=result)


def mesh_tints(export, palette, origin, width, depth):
    """Read exact exported top faces to retain biome tint where it was sampled."""
    wanted = {top: i+1 for i,(top,_,_) in enumerate(palette) if i in (1,4,6,9)}
    tint = np.zeros((3,depth,width), dtype=np.uint8)
    family = np.zeros((depth,width), dtype=np.uint8)
    height = np.full((depth,width), -1000., dtype=np.float32)
    attrs = {b"position": 12,b"normal": 3,b"color": 3,b"uv": 8,b"ao": 1,b"blocklight": 1,b"sunlight": 1}
    for path in (export/"tiles/0").rglob("*.prbm.gz"):
        parts=path.relative_to(export/"tiles/0").parts
        j=next(i for i,x in enumerate(parts) if x.startswith("z"))
        x=int("".join(parts[:j])[1:])*32+2-origin[0]
        z=int("".join(parts[j:])[1:].removesuffix(".prbm.gz"))*32+2-origin[1]
        if x+33<0 or z+33<0 or x>=width or z>=depth:
            continue
        raw=gzip.decompress(path.read_bytes())
        if raw[0]!=1 or raw[1]&0xe0:
            continue # this export uses little-endian unindexed PRBM v1
        count=int.from_bytes(raw[2:5],"little")
        offset=8
        starts={}
        for _ in range(raw[1]&31):
            end=raw.index(0,offset)
            name=raw[offset:end]
            offset=(end+5)&~3
            starts[name]=offset
            offset+=count*attrs[name]
        offset=(offset+3)&~3
        pos=np.frombuffer(raw,"<f4",count*3,starts[b"position"]).reshape(-1,3)
        normal=np.frombuffer(raw,np.int8,count*3,starts[b"normal"]).reshape(-1,3)
        colors=np.frombuffer(raw,np.uint8,count*3,starts[b"color"]).reshape(-1,3)
        while (mat:=struct.unpack_from("<I",raw,offset)[0])!=0xffffffff:
            _,first,n=struct.unpack_from("<III",raw,offset)
            offset+=12
            if mat not in wanted or not n:
                continue
            tri=pos[first:first+n].reshape(-1,3,3).mean(axis=1)
            col=colors[first:first+n:3]
            ax=np.floor(tri[:,0]+x).astype(int)
            az=np.floor(tri[:,2]+z).astype(int)
            keep=(normal[first:first+n:3,1]>75)&(ax>=0)&(az>=0)&(ax<width)&(az<depth)
            ax,az,y,col=ax[keep],az[keep],tri[keep,1],col[keep]
            update=y>=height[az,ax]
            order=np.argsort(y[update],kind="stable")
            iz,ix=az[update][order],ax[update][order]
            height[iz,ix]=y[update][order]
            tint[:,iz,ix]=col[update][order].T
            family[iz,ix]=wanted[mat]
    return tint,family


def write_vertical_probe(lod, export):
    # Hold the horizontal grid and material field fixed; quantize only vertical boundaries.
    coarse = [[(lo//2*2,hi//2*2,kind) for lo,hi,kind in column if lo//2 < hi//2]
              for column in lod["columns"]]
    encoded = json.dumps(dict(lod, columns=coarse),separators=(",",":")).encode()
    (export/"terrain-spans-fine-y2.json.gz").write_bytes(gzip.compress(encoded,mtime=0))

def main(region,export):
    width,depth=spans.WIDTH*4,spans.DEPTH*4
    spans.WIDTH,spans.DEPTH,spans.STEP=width,depth,1
    columns,covered=spans.region_columns(region)
    records=json.loads(gzip.decompress((export/"textures.json.gz").read_bytes()))
    ids={r["resourcePath"].split("/")[-1]:i for i,r in enumerate(records)}
    palette=[(ids[top],ids[side],tint) for top,side,tint in spans.MATERIALS]
    # Finer XY geometry, with the same one-block vertical steps as the original.
    lod=lod_spans(columns[1::2,1::2],covered[1::2,1::2],spans.ORIGIN,[width//2,depth//2],2)
    lod["palette"]=palette
    (export/"terrain-spans-fine.json.gz").write_bytes(gzip.compress(json.dumps(lod,separators=(",",":")).encode(),mtime=0))
    write_vertical_probe(lod, export)

    highest=np.where(columns>0,np.arange(columns.shape[-1])+spans.Y0+1,0).max(axis=-1).astype(np.uint16)
    planes=[(highest&255).astype(np.uint8),(highest>>8).astype(np.uint8)]
    for d in range(DEPTH_SAMPLES):
        y=highest.astype(np.int32)-spans.Y0-1-d
        plane=np.take_along_axis(columns,np.clip(y,0,columns.shape[-1]-1)[...,None],axis=2)[...,0]
        planes.append(np.where((y>=0)&covered,plane,0).astype(np.uint8))
    tint,family=mesh_tints(export,palette,spans.ORIGIN,width,depth)
    planes.extend([*tint,family])
    header=struct.pack("<HHB",width,depth,len(planes))
    data=header+np.stack(planes).tobytes()
    (export/"terrain-surfaces.bin.gz").write_bytes(gzip.compress(data,mtime=0))
    print(f"{width} x {depth}, {len(planes)} planes; {np.count_nonzero(family)} projected exact tints")


if __name__=="__main__":
    main(*(Path(p) for p in sys.argv[1:]))
