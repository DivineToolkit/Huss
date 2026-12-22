"""Adds each part's original texture hashes to crates/huss-zzz/src/zzz_index.json, from the asset repo's
hash.json files (leotorrez/ZZ-Model-Importer-Assets). A mod's `this = ResourceX` on one of these hashes swaps
that part's texture, and a part the mod draws without binding a colour map shows the game's own.

python scripts/zzz-texture-index.py
"""
import json, urllib.request, urllib.parse

PATH = 'crates/huss-zzz/src/zzz_index.json'
ix = json.load(open(PATH, encoding='utf-8'))
base = f"https://raw.githubusercontent.com/{ix['repo']}/{ix['branch']}/{ix['folder']}"
for name, agent in sorted(ix['agents'].items()):
    url = base + urllib.parse.quote(name) + '/hash.json'
    try:
        comps = json.load(urllib.request.urlopen(urllib.request.Request(url, headers={'User-Agent': 'Huss'}), timeout=60))
    except Exception as e:
        print(name, 'failed', e)
        continue
    by = {(c['component_name'], c['ib'].lower()): c for c in comps}
    for c in agent['components']:
        src = by.get((c['component_name'], c['ib'].lower()))
        if not src:
            print(name, c['component_name'], 'not in hash.json')
            continue
        # per object: {"Diffuse": hash, "LightMap": hash, ...}
        c['textures'] = [{t[0]: t[2].lower() for t in obj if len(t) >= 3} for obj in src.get('texture_hashes', [])]
    print(name, sum(len(c.get('textures', [])) for c in agent['components']))
open(PATH, 'w', encoding='utf-8', newline='\n').write(json.dumps(ix, ensure_ascii=False, separators=(',', ':')))
