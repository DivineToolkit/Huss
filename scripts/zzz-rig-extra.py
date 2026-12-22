"""Adds to crates/huss-zzz/src/zzz_rigs.json the game's characters and outfits that the asset repo's library does not
have yet (new agents such as Pheony), keyed by the game's own codename, so a mod made for one of them still opens on
the game's skeleton, face and animations. Same fields as zzz-rig-index.py writes; the agent's materials come after
with zzz-mat-index.py, and every agent's mesh layouts (how mods are matched to one) with zzz-mesh-layouts.py.

Input: assets.tsv, type<TAB>name<TAB>blk number for every Animator, Mesh and AnimationClip in the game's asset map.

python scripts/zzz-rig-extra.py <assets.tsv>
"""
import collections, json, re, sys

path = 'crates/huss-zzz/src/zzz_rigs.json'
rigs = json.load(open(path))
anims, meshes, clips = (collections.defaultdict(set) for _ in range(3))
for line in open(sys.argv[1], encoding='utf-8'):
    t, n, b = line.rstrip('\n').split('\t')
    if t in ('Animator', 'Mesh', 'AnimationClip'):
        {'Animator': anims, 'Mesh': meshes, 'AnimationClip': clips}[t][n].add(b)
avatars = sorted(n[:-6] for n in anims if re.match(r'^Avatar_(Female|Male)_Size\d+_.*_Model$', n))
short = {re.sub(r'^Avatar_(Female|Male)_Size\d+_', '', a): a for a in avatars}
used = {e['avatar'] for e in rigs['agents'].values()}
added = []
for code, av in sorted(short.items()):
    if av in used or code in rigs['agents']:
        continue
    prefix = code.split('_')[0] + '_'
    # a character or outfit has a body of its own; weapons, hands, pots and the like are rigs of their own: left out
    own = [n for n in meshes if n.startswith(code + '_') and not re.search(r'_(LOD\d|UI)$', n)]
    if not any(re.search(r'Body', n) for n in own):
        continue
    base_code = code.split('_')[0]
    base = short.get(base_code) if base_code != code else None
    model = sorted(anims.get(av + '_Model', []))
    ms = {}
    for n, bs in meshes.items():
        if n.startswith(prefix) and not re.search(r'_(LOD\d|UI)$', n):
            inm = [b for b in bs if b in model]
            ms[n] = sorted(inm or bs)[0]
    cl = collections.defaultdict(set)
    for a in {av, base} - {None}:
        for n, bs in clips.items():
            if n.startswith(a + '_Ani_'):
                cl[n[len(a) + 1:]] |= {(a, b) for b in bs}
    need, pick = set(cl), collections.defaultdict(list)
    while need:
        (a, b), _ = collections.Counter(x for n in need for x in cl[n]).most_common(1)[0]
        got = [n for n in need if (a, b) in cl[n]]
        for n in sorted(got):
            pick[b].append(n if a == av else '^' + n)
        need -= set(got)
    rigs['agents'][code] = {'avatar': av, 'base': base, 'model': model, 'meshes': ms, 'clips': dict(pick)}
    added.append(code)
json.dump(rigs, open(path, 'w'), separators=(',', ':'), sort_keys=True)
print(len(added), 'added:', added)
