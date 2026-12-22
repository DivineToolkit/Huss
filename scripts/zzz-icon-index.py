"""Adds each agent's in-game round icon (IconRoleCircle<n>) to crates/huss-zzz/src/zzz_rigs.json.

Only the icon's asset name and the Blocks file that holds it go in the index; Huss reads the picture itself from the
player's own install (extract.rs). The link between an agent and its icon comes from the game's avatar tables
(AvatarBaseTemplateTb: id -> model asset name, AvatarUITemplateTb: id -> asset path hashes), as datamined into
ZenlessData's FileCfg, and an AnimeStudio asset map (path hash = an entry's Container).

usage: python scripts/zzz-icon-index.py <AvatarBaseTemplateTb.json> <AvatarUITemplateTb.json> <asset map json>...
"""
import json
import os
import sys

RIGS = os.path.join(os.path.dirname(__file__), '..', 'crates', 'huss-zzz', 'src', 'zzz_rigs.json')


def rows(path):
    d = json.load(open(path, encoding='utf-8'))
    return next(v for v in d.values() if isinstance(v, list))


def main():
    base_tb, ui_tb, maps = sys.argv[1], sys.argv[2], sys.argv[3:]
    # the obfuscated keys: the id is the one int field every row has first; the model name is the
    # "Avatar_*" string without a suffix; the round icon is the hash that maps to an IconRoleCircle texture
    avatar_of = {}
    for r in rows(base_tb):
        vals = list(r.values())
        names = [v for v in vals if isinstance(v, str) and v.startswith('Avatar_') and v.count('_') == 3]
        if names:
            avatar_of[vals[0]] = names[0]
    textures = {}
    for m in maps:
        for e in json.load(open(m, encoding='utf-8'))['AssetEntries']:
            if e['Type'] == 'Texture2D' and e['Name'].startswith(('IconRoleCircle', 'IconNPCCircle')):
                textures[e['Container']] = (e['Name'], os.path.splitext(os.path.basename(e['Source']))[0])
    icon_of = {}
    for r in rows(ui_tb):
        vals = list(r.values())
        for v in vals:
            if isinstance(v, int) and str(v) in textures and vals[0] in avatar_of:
                icon_of[avatar_of[vals[0]]] = textures[str(v)]
    def find(avatar):
        # the agent's own icon, else the one of the name it extends (an outfit "Alice_Swimwear", "AriaIdol")
        if not avatar:
            return None
        if avatar in icon_of:
            return icon_of[avatar]
        stems = [a for a in icon_of if avatar.startswith(a)]
        return icon_of[max(stems, key=len)] if stems else None

    doc = json.load(open(RIGS, encoding='utf-8'))
    agents = doc['agents']
    got = 0
    for name, e in agents.items():
        hit = find(e.get('avatar')) or find(e.get('base'))
        if hit:
            e['icon'] = {'name': hit[0], 'blk': hit[1]}
            got += 1
        else:
            e.pop('icon', None)
    json.dump(doc, open(RIGS, 'w'), separators=(',', ':'), sort_keys=True)
    print(f'{got} of {len(agents)} agents have an icon; none for', [k for k, e in agents.items() if 'icon' not in e])
    for n in ('Pheony', 'Miyabi', 'Jane', 'Belle', 'Aria', 'Pheony_Youth'):
        print(n, agents.get(n, {}).get('icon'))


main()
