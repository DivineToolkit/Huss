"""Adds to crates/huss-zzz/src/zzz_rigs.json each agent's mesh layouts: for every game mesh it draws, the submeshes as
(first index, index count). A mod names those numbers (match_first_index, match_index_count) for what it draws over,
so Huss can tell whose mod it is when it does not know its hashes (extract::match_layout).

An outfit's meshes count for the outfit; the base character's for the base and for each of its outfits (an outfit
mod usually keeps the base hair and face).

Input: a folder of the meshes as AnimeStudio's JSON (--types Mesh --export_type JSON), named <mesh>.json.

python scripts/zzz-mesh-layouts.py <mesh json folder>
"""
import json, os, re, sys

path = 'crates/huss-zzz/src/zzz_rigs.json'
rigs = json.load(open(path))
src = sys.argv[1]


def code(avatar):
    return re.sub(r'^Avatar_(Female|Male)_Size\d+_', '', avatar)


codes = sorted({code(e['avatar']) for e in rigs['agents'].values()}, key=len, reverse=True)


def owner(mesh):
    """The most specific game codename the mesh's name starts with."""
    return next((c for c in codes if mesh.startswith(c + '_')), None)


cache, missing = {}, set()


def layout(mesh):
    if mesh not in cache:
        f = os.path.join(src, mesh + '.json')
        if not os.path.isfile(f):
            missing.add(mesh)
            cache[mesh] = None
        else:
            d = json.load(open(f, encoding='utf-8'))
            size = 4 if d.get('m_IndexFormat') == 1 else 2
            cache[mesh] = [[s['firstByte'] // size, s['indexCount']] for s in d.get('m_SubMeshes', []) if s.get('indexCount')]
    return cache[mesh]


for name, e in rigs['agents'].items():
    me = code(e['avatar'])
    base = me.split('_')[0]
    out = {}
    for mesh in e['meshes']:
        o = owner(mesh)
        if o not in (me, base) and o is not None:
            continue
        lay = layout(mesh)
        if lay:
            out[mesh] = lay
    e['layouts'] = out
json.dump(rigs, open(path, 'w'), separators=(',', ':'), sort_keys=True)
print(len(rigs['agents']), 'agents;', len(missing), 'meshes not exported:', sorted(missing)[:20])
