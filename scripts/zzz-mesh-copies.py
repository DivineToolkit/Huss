"""Writes crates/huss-zzz/src/zzz_mesh_copies.json: for each agent, the other Blocks files that hold a copy of one of
its renderer meshes (agent -> {Blocks file: [mesh asset, ...]}).

The game ships several copies of the same renderer mesh (the prefab's, mesh-only patch files, UI and cutscene
copies). Which one the running game binds is decided at runtime, and a mod is made against the copy its maker's game
drew. The replay loader (huss-zzz replay::table) builds every distinct copy so it can draw the one whose hashes a
mod names.

Input: an AnimeStudio asset map of the whole game as a TSV of (type, name, Blocks file) lines, made with
  AnimeStudio.CLI.exe <Blocks dir> <out> --game ZZZ --map_op AssetMap --map_type JSON
and flattened to `Type<TAB>Name<TAB>blk number` per entry.

python scripts/zzz-mesh-copies.py <assets.tsv>
"""
import collections, json, sys

tsv = sys.argv[1]
rigs = json.load(open('crates/huss-zzz/src/zzz_rigs.json', encoding='utf-8'))['agents']
where = collections.defaultdict(set)  # mesh asset -> Blocks files
for line in open(tsv, encoding='utf-8', errors='replace'):
    q = line.rstrip('\n').split('\t')
    if len(q) >= 3 and q[0] == 'Mesh':
        where[q[1]].add(q[2])
out = {}
for agent, e in sorted(rigs.items()):
    assets = {(v.split('|')[1] if '|' in v else r) for r, v in e['meshes'].items()}
    prim = {v.split('|')[0] for v in e['meshes'].values()}
    extra = collections.defaultdict(set)
    for a in assets:
        for blk in where.get(a, ()):
            if blk not in prim:
                extra[blk].add(a)
    if extra:
        out[agent] = {b: sorted(v) for b, v in sorted(extra.items())}
json.dump({'agents': out}, open('crates/huss-zzz/src/zzz_mesh_copies.json', 'w', encoding='utf-8'), separators=(',', ':'), sort_keys=True)
print(len(out), 'agents with mesh copies')
