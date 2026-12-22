"""Adds to crates/huss-zzz/src/zzz_rigs.json the size of every game mesh each agent's renderers draw (`meshes`):
`mesh_sizes`, renderer -> {verts: vertex count, subs: [[first index, index count, vertex count], ...]}.

A mod's index ranges (match_first_index, match_index_count) and the vertex counts it was made against are the game
mesh's own numbers, so these tell Huss whose mod it is (extract::identify).

`layouts` (zzz-mesh-layouts.py) keeps the numbers of an older game version, which older mods were made against;
these are the game's as it is now.

The meshes are read with AnimeStudio, one Blocks file at a time (a name can be in several files), a few at once, and
kept small in <out dir> as <blk>_<asset>.json (the `meshes` value), so a second run only reads what is missing.

python scripts/zzz-mesh-export.py <Blocks dir> <AnimeStudio.CLI.exe> <work dir> <out dir>
"""
import concurrent.futures as cf, collections, json, os, re, shutil, subprocess, sys

blocks, studio, work, out_dir = sys.argv[1:5]
path = 'crates/huss-zzz/src/zzz_rigs.json'
all_rigs = json.load(open(path, encoding='utf-8'))
rigs = all_rigs['agents']
os.makedirs(out_dir, exist_ok=True)

# Blocks file -> the mesh assets wanted from it
want = collections.defaultdict(set)
for e in rigs.values():
    for renderer, at in e['meshes'].items():
        blk, _, asset = at.partition('|')
        want[blk].add(asset or renderer)


def file_of(blk, asset):
    return os.path.join(out_dir, f'{blk}_{asset}.json')


def exact(name):
    return ''.join(c if c.isalnum() or c == '_' else '\\' + c for c in name)


def small(d):
    size = 4 if d.get('m_IndexFormat') == 1 else 2
    return {
        'name': d.get('m_Name'),
        'verts': d.get('m_VertexCount', 0),
        'subs': [[s['firstByte'] // size, s['indexCount'], s.get('vertexCount', 0)] for s in d.get('m_SubMeshes', []) if s.get('indexCount')],
    }


def one(blk):
    todo = {a for a in want[blk] if not os.path.isfile(file_of(blk, a))}
    if not todo:
        return blk, 0, 0
    d = os.path.join(work, blk)
    inp, out = os.path.join(d, 'in'), os.path.join(d, 'out')
    shutil.rmtree(d, ignore_errors=True)
    os.makedirs(inp)
    shutil.copy(os.path.join(blocks, blk + '.blk'), inp)
    names = '|'.join(exact(a) for a in sorted(todo))
    subprocess.run([studio, inp, out, '--game', 'ZZZ', '--types', 'Mesh', '--names', f'^({names})$', '--export_type', 'JSON'],
                   capture_output=True, creationflags=0x08000000)
    got = 0
    for r, _, fs in os.walk(out):
        for f in fs:
            if not f.lower().endswith('.json'):
                continue
            try:
                d2 = json.load(open(os.path.join(r, f), encoding='utf-8'))
            except Exception:
                continue
            info = small(d2)
            if info['name'] in todo and not os.path.isfile(file_of(blk, info['name'])):
                json.dump(info, open(file_of(blk, info['name']), 'w', encoding='utf-8'))
                got += 1
    shutil.rmtree(d, ignore_errors=True)
    return blk, len(todo), got


with cf.ThreadPoolExecutor(4) as ex:
    for i, (blk, n, got) in enumerate(ex.map(one, sorted(want))):
        print(i, blk, n, got, flush=True)
missing = sorted(f'{b}|{a}' for b in want for a in want[b] if not os.path.isfile(file_of(b, a)))
print(len(missing), 'meshes not exported:', missing[:40])

for e in rigs.values():
    sizes = {}
    for renderer, at in e['meshes'].items():
        blk, _, asset = at.partition('|')
        f = file_of(blk, asset or renderer)
        if os.path.isfile(f):
            info = json.load(open(f, encoding='utf-8'))
            if info['subs']:
                sizes[renderer] = {'verts': info['verts'], 'subs': info['subs']}
    e['mesh_sizes'] = sizes
json.dump(all_rigs, open(path, 'w', encoding='utf-8'), separators=(',', ':'), sort_keys=True)
