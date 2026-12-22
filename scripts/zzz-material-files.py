"""Adds `material_files` to crates/huss-zzz/src/zzz_rigs.json: for each agent, every game file (Blocks\\<n>.blk)
that holds one of its materials (MAT_<Code>_*, its base's too). A material can sit in several files, and the game's
textures for it (the face's colour map, say) sit in only one of them: `materials` keeps the fewest files that hold
every material once, this keeps them all, so Huss can read the agent's textures from the user's install.

Input: a material list in the form `Material<TAB><name><TAB><PathID><TAB><n>.blk` (one per line), as cut from the
asset map AnimeStudio writes for the game's Blocks folder.

python scripts/zzz-material-files.py <materials.tsv>
"""
import collections, json, re, sys

SKIP = re.compile(r'_(UI|LOD\d|NPCFX|Outline)(_|$)', re.I)

path = 'crates/huss-zzz/src/zzz_rigs.json'
rigs = json.load(open(path))
files = collections.defaultdict(set)  # material name -> blk numbers
with open(sys.argv[1], encoding='utf-8', errors='replace') as f:
    for line in f:
        parts = line.rstrip('\n').split('\t')
        if len(parts) < 4 or parts[0] != 'Material' or not parts[1].startswith('MAT_') or SKIP.search(parts[1]):
            continue
        files[parts[1]].add(parts[3].removesuffix('.blk'))

code = lambda a: re.sub(r'^Avatar_(Female|Male)_Size\d+_', '', a).split('_')[0]
for name, e in rigs['agents'].items():
    prefixes = {code(e['avatar'])}
    if e.get('base'):
        prefixes.add(code(e['base']))
    got = sorted({b for n, bs in files.items() if any(n.startswith(f'MAT_{p}_') for p in prefixes) for b in bs})
    e['material_files'] = got
    if not got:
        print('no material files:', name)
json.dump(rigs, open(path, 'w'), separators=(',', ':'), sort_keys=True)
print(len(rigs['agents']), 'agents;', sum(len(e['material_files']) for e in rigs['agents'].values()), 'files')
