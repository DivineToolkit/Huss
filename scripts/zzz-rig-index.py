"""Builds crates/huss-zzz/src/zzz_rigs.json: for each library agent, the game files (Blocks\\<n>.blk) that hold its
Animator, its meshes and its clips, so Huss can pull an agent's rig from the user's own game install.

Inputs (made with AnimeStudio from the game's Blocks folder, see the ZZZ notes):
  assets.tsv      type<TAB>name<TAB>blk number, for every Animator, Mesh and AnimationClip in the asset map
  face_match.json library agent -> [game face texture, difference, ...]: the game's codename for each agent,
                  found by matching the library's face texture to the game's <Codename>_Face_D

python scripts/zzz-rig-index.py <assets.tsv> <face_match.json> <out.json>
"""
import collections, json, re, sys

assets, faces, out_path = sys.argv[1:4]
lib = sorted(json.load(open('crates/huss-zzz/src/zzz_index.json'))['agents'])
fm = json.load(open(faces))
anims, meshes, clips = (collections.defaultdict(set) for _ in range(3))
for line in open(assets, encoding='utf-8'):
    t, n, b = line.rstrip('\n').split('\t')
    {'Animator': anims, 'Mesh': meshes, 'AnimationClip': clips}[t][n].add(b)
avatars = sorted(n[:-6] for n in anims if re.match(r'^Avatar_(Female|Male)_Size\d+_.*_Model$', n))
short = {re.sub(r'^Avatar_(Female|Male)_Size\d+_', '', a): a for a in avatars}
# outfits the game keeps as their own avatar (by name); the others use the base agent's
outfit = {'AliceSummer': 'Alice_Swimwear', 'BelleSummer': 'Belle_Swimwear', 'EllenCampus': 'EllenOnCampus',
          'ManatoWhite': 'Norano_WhiteHeart', 'MiyabiBlossom': 'Unagi_Blossom', 'NicoleCutie': 'Nostradamus_CunningCutie',
          'VelinaLeisure': 'Velina_Leisure', 'WiseSkies': 'Wise_Skies', 'WiseSummer': 'Wise_Swimwear',
          'YeShunguangDawnlight': 'Zhenzhen_Dawnlight', 'YixuanTrailsOfInk': 'YiXuan_TrailsofInk',
          'YuzuhaSummer': 'Yuzuha_Swimwear', 'Soldier0': 'SilverAnby', 'BillyStarlight': 'SPBilly',
          'AstraChandelier': 'Astra_Chandelier'}
# agents whose face texture has no exact match in the game (or none in the library)
by_name = {'Astra': 'Astra', 'AstraChandelier': 'Astra', 'Lucy': 'Lucy', 'LucySummer': 'Lucy', 'Banyue': 'BanYue',
           'Pyrois': 'Pyrois', 'Remielle': 'Remielle_Origin', 'RemielleMoonlight': 'Remielle_Origin',
           'RemielleSummer': 'Remielle_Origin'}
out, skipped = {}, []
for l in lib:
    code = by_name.get(l) or (fm[l][0][:-7] if l in fm and fm[l][1] < 0.01 else None)
    if code not in short:
        skipped.append((l, code))
        continue
    base = short[code]
    av = short.get(outfit.get(l, ''), base)
    model = sorted(anims.get(av + '_Model', []))
    prefix = code.split('_')[0] + '_'
    ms = {}
    for n, bs in meshes.items():
        if n.startswith(prefix) and not re.search(r'_(LOD\d|UI)$', n):
            inm = [b for b in bs if b in model]
            ms[n] = sorted(inm or bs)[0]
    cl = collections.defaultdict(set)
    for a in {base, av}:
        for n, bs in clips.items():
            if n.startswith(a + '_Ani_'):
                cl[n[len(a) + 1:]] |= {(a, b) for b in bs}
    # few files: take the one with the most clips still needed, again and again
    need, pick = set(cl), collections.defaultdict(list)
    while need:
        (a, b), _ = collections.Counter(x for n in need for x in cl[n]).most_common(1)[0]
        got = [n for n in need if (a, b) in cl[n]]
        for n in sorted(got):
            pick[b].append(n if a == av else '^' + n)  # ^: the base agent's clip
        need -= set(got)
    out[l] = {'avatar': av, 'base': base if base != av else None, 'model': model, 'meshes': ms, 'clips': dict(pick)}
json.dump({'agents': out}, open(out_path, 'w'), separators=(',', ':'), sort_keys=True)
print(len(out), 'agents; skipped', skipped)
