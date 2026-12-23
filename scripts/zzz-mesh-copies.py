"""Writes crates/huss-zzz/src/zzz_mesh_copies.json: for each agent, every copy of every renderer mesh the game ships
(agent -> [{r: renderer, a: mesh asset, b: Blocks file, rig, lod, opt}]).

The game ships several copies of one renderer's mesh: the prefab's, LOD-group blocks (<name>, <name>_LOD1, _LOD2
together), SeparateMesh_<avatar>_Model_<renderer> loader copies, and static UI/cutscene copies. Which one the running
game binds is decided at runtime, and a mod is made against the copy its maker's game drew. The replay loader
(huss-zzz replay::table) builds every copy, exporting each block on its own (a joint export keeps one mesh per name),
and picks per mod.

Also listed (spike S3, research/S3-render.md):
- weapon renderers, from SeparateMesh_<avatar>_Weapon_Model_<renderer> (zzz_rigs.json does not list them);
- optional renderers: other meshes named <prefix>_*, <prefix> the first word of the agent's renderer names (outfit
  parts such as JaneDoe_Nocturne_Body, extra weapons): drawn only when a mod hooks them (`opt`);
- `lod`: the copy's block also holds <asset>_LOD1 (the in-game LODGroup set), which the no-mod copy rule prefers;
- `rig`: the copy zzz_rigs.json names.

Input: an AnimeStudio asset map of the whole game as a TSV of (type, name, Blocks file) lines, made with
  AnimeStudio.CLI.exe <Blocks dir> <out> --game ZZZ --map_op AssetMap --map_type JSON
and flattened to `Type<TAB>Name<TAB>blk number` per entry.

python scripts/zzz-mesh-copies.py <assets.tsv>
"""
import collections, json, re, sys

tsv = sys.argv[1]
rigs = json.load(open('crates/huss-zzz/src/zzz_rigs.json', encoding='utf-8'))['agents']
meshes = []  # (name, blk)
for line in open(tsv, encoding='utf-8', errors='replace'):
    q = line.rstrip('\n').split('\t')
    if len(q) >= 3 and q[0] == 'Mesh':
        meshes.append((q[1], q[2]))
names_in = collections.defaultdict(set)  # blk -> mesh names
for n, b in meshes:
    names_in[b].add(n)
lod_rx = re.compile(r'_LOD\d+$')
out = {}
for agent, e in sorted(rigs.items()):
    assets = {r: (v.split('|')[1] if '|' in v else r) for r, v in e['meshes'].items()}
    rig_blk = {r: v.split('|')[0] for r, v in e['meshes'].items()}
    inv = collections.defaultdict(list)
    for r, a in assets.items():
        inv[a].append(r)
    av = e.get('avatar') or ''
    sep = re.compile(r'^SeparateMesh_' + re.escape(av) + r'(_[A-Za-z0-9]+)?_Model_(.+)$') if av else None
    copies = {}  # (renderer, blk) -> asset
    optional = set()
    for n, b in meshes:
        if n in inv:
            for r in inv[n]:
                copies[(r, b)] = n
        elif sep:
            m = sep.match(n)
            if m and not lod_rx.search(m.group(2)):
                sub, r = m.group(1) or '', m.group(2)
                if r in assets or sub.lower() == '_weapon':
                    copies[(r, b)] = n
    for r, a in assets.items():
        copies.setdefault((r, rig_blk[r]), a)
    prefixes = {r.split('_')[0] + '_' for r in rig_blk if '_' in r}
    known = set(assets.values()) | {r for r, _ in copies}
    for n, b in meshes:
        if n not in known and any(n.startswith(p) for p in prefixes) and not lod_rx.search(n) and not n.startswith('SeparateMesh_'):
            copies[(n, b)] = n
            optional.add(n)
    rows = []
    for (r, b), a in sorted(copies.items()):
        rows.append({'r': r, 'a': a, 'b': b, 'rig': rig_blk.get(r) == b, 'lod': (a + '_LOD1') in names_in[b], 'opt': r in optional})
    out[agent] = rows
json.dump({'agents': out}, open('crates/huss-zzz/src/zzz_mesh_copies.json', 'w', encoding='utf-8'), separators=(',', ':'), sort_keys=True)
print(len(out), 'agents,', sum(len(v) for v in out.values()), 'copies,', sum(sum(1 for x in v if x['opt']) for v in out.values()), 'optional')
