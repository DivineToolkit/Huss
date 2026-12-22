"""Sets each agent's `meshes` in crates/huss-zzz/src/zzz_rigs.json from the renderers its Animator really has
(zzz-renderers.py) and where the game keeps each one's mesh. Without the right mesh Huss cannot tell which bones a
mod's vertices follow, and the mod stays in its rest pose.

Since 2.0 the game keeps most meshes apart from their character as `SeparateMesh_<avatar>_Model_<renderer>`, often in
another Blocks file; some agents' renderers do not even share the avatar's name (Nicole's are "NuoCha_..."). A
renderer's mesh is, in order: SeparateMesh_<its avatar>_Model_<renderer>, any SeparateMesh_..._Model_<renderer>, or
the plain <renderer> (in one of the Animator's own files when it is in several). One kept apart is written
`<blk>|<asset name>`, which extract.rs reads.

python scripts/zzz-mesh-index.py <assets.tsv> <renderers.json>
  assets.tsv: type<TAB>name<TAB>path id<TAB>blk file, for the whole game (AnimeStudio's asset map)
"""
import collections, json, re, sys

path = 'crates/huss-zzz/src/zzz_rigs.json'
rigs = json.load(open(path, encoding='utf-8'))
renderers = json.load(open(sys.argv[2], encoding='utf-8'))
plain, sep = collections.defaultdict(set), collections.defaultdict(set)
for line in open(sys.argv[1], encoding='utf-8', errors='replace'):
    p = line.rstrip('\n').split('\t')
    if len(p) < 4 or p[0] != 'Mesh' or re.search(r'_LOD\d+$', p[1]):
        continue
    blk = p[3].removesuffix('.blk')
    m = re.match(r'^SeparateMesh_(.+)_Model_(.+)$', p[1])
    if m:
        sep[m.group(2)].add((m.group(1), p[1], blk))
    else:
        plain[p[1]].add(blk)

stats, missing = collections.Counter(), {}
for key, e in rigs['agents'].items():
    names = renderers.get(key)
    if not names:
        continue
    model = set(e['model'])
    out, lost = {}, []
    for r in names:
        if re.match(r'^(Bip\d|Root$|FX_|Bone_|Loc_|Ctr_|Skn_)', r):
            continue
        own = sorted(x for x in sep.get(r, ()) if x[0] == e['avatar'])
        other = sorted(sep.get(r, ()))
        if own or other:
            _, asset, _ = (own or other)[0]
            blks = sorted(x[2] for x in (own or other) if x[1] == asset)
            inm = [b for b in blks if b in model]
            out[r] = f'{(inm or blks)[0]}|{asset}'
            stats['separate'] += 1
        elif r in plain:
            blks = sorted(plain[r])
            inm = [b for b in blks if b in model]
            out[r] = (inm or blks)[0]
            stats['plain'] += 1
        else:
            lost.append(r)
    e['meshes'] = out
    if lost:
        missing[key] = lost
json.dump(rigs, open(path, 'w', encoding='utf-8'), separators=(',', ':'), sort_keys=True)
print(dict(stats))
print('agents with no body mesh:', sorted(k for k, e in rigs['agents'].items() if not any('Body' in n for n in e['meshes'])))
for k, v in sorted(missing.items())[:40]:
    print('  not found', k, v[:6])
