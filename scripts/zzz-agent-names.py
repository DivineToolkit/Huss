"""Adds to crates/huss-zzz/src/zzz_rigs.json each agent's English names as the game shows them ("Phoenix" for the
avatar the game calls Pheony, "Eldreda Sunbringer" for Sunbringer), so Huss can tell whose mod it is from the names a
mod gives its parts (TextureOverridePhoenixBodyA) when its numbers do not say (extract::identify).

The names come from the game's own text: every language's text map keeps an agent's English name under
`<avatar>_En` and `<avatar>_En_FullName`. Some agents are named in the text under another key than their model's
avatar (Sunbringer's model, "Eldreda" in the text); the agent's icon links the two: the skill table pairs each
`IconRole<n>` with the text key, and zzz_rigs.json has each agent's `IconRoleCircle<n>`.

Input: folders of the game's TextAssets, read with AnimeStudio from the Blocks\\Data folders
(`AnimeStudio.CLI.exe <Data folder> <out> --game ZZZ --types TextAsset`): the StreamingAssets one first, then the
Persistent one (newer text wins).

python scripts/zzz-agent-names.py <TextAsset folder> [<TextAsset folder> ...]
"""
import collections, json, os, re, struct, sys

path = 'crates/huss-zzz/src/zzz_rigs.json'
rigs = json.load(open(path, encoding='utf-8'))

KEY = re.compile(rb'(Avatar_(?:Female|Male)_Size\d\d_[A-Za-z0-9_]+?_En(?:_FullName)?)\x00')
ICON = re.compile(rb'IconRole/UnPacker/IconRole(\d+)\x00')
AVATAR = re.compile(rb'(Avatar_(?:Female|Male)_Size\d\d_[A-Za-z0-9_]+)\x00')


def value_before(b, s):
    """The text map keeps a value just before its key, both as (u32 length, bytes, NUL)."""
    for st in range(s - 6, max(4, s - 400), -1):
        n = struct.unpack('<I', b[st - 4:st])[0]
        if 0 < n < 300 and st + n < s - 4 and b[st + n] == 0 and b'\0' not in b[st:st + n] and s - 4 - (st + n) <= 4:
            return b[st:st + n].decode('utf-8', 'replace')
    return None


names = {}  # text key -> English name
icon_key = {}  # icon number -> text key
for folder in sys.argv[1:]:
    seen = collections.defaultdict(collections.Counter)
    for f in sorted(os.listdir(folder)):
        b = open(os.path.join(folder, f), 'rb').read()
        for m in KEY.finditer(b):
            s = m.start()
            if struct.unpack('<I', b[s - 4:s])[0] != m.end() - 1 - s:
                continue
            v = value_before(b, s)
            # an English name: Latin letters (a config table keeps the key's own name there instead)
            if v and re.fullmatch(r"[A-Za-z][A-Za-z0-9 .'&-]*", v) and not v.startswith('Avatar_'):
                seen[m.group(1).decode()][v] += 1
        for m in ICON.finditer(b):
            a = AVATAR.search(b, m.end(), m.end() + 64)
            if a:
                icon_key[int(m.group(1))] = a.group(1).decode()
    for k, c in seen.items():
        names[k] = c.most_common(1)[0][0]

def code(avatar):
    rest = re.sub(r'^Avatar_(Female|Male)_Size\d+_', '', avatar)
    return rest.split('_')[0]


# an icon counts only when one character has it (the index gives a few agents another one's icon)
icon_codes = collections.defaultdict(set)
for e in rigs['agents'].values():
    m = re.search(r'(\d+)$', (e.get('icon') or {}).get('name', ''))
    if m:
        icon_codes[int(m.group(1))].add(code(e['avatar']))

done = 0
for key, e in rigs['agents'].items():
    # the agent's own avatar, else (an outfit) its base character's, else the avatar without its last words
    # (`Avatar_Female_Size02_Remielle_Origin` is named as `Avatar_Female_Size02_Remielle`)
    parts = e['avatar'].split('_')
    shorter = ['_'.join(parts[:n]) for n in range(len(parts) - 1, 3, -1)]
    own = [a for a in [e['avatar'], e.get('base')] + shorter if a and names.get(a + '_En')]
    keys = own[:1]
    m = re.search(r'(\d+)$', (e.get('icon') or {}).get('name', ''))
    if m and len(icon_codes[int(m.group(1))]) == 1 and int(m.group(1)) in icon_key:
        keys.append(icon_key[int(m.group(1))])
    got = []
    for k in keys:
        for suffix in ('_En', '_En_FullName'):
            v = names.get(k + suffix)
            if v and v not in got:
                got.append(v)
    if got:
        e['names'] = got
        done += 1
    else:
        e.pop('names', None)
json.dump(rigs, open(path, 'w', encoding='utf-8'), separators=(',', ':'), sort_keys=True)
print(done, 'of', len(rigs['agents']), 'agents named')
for key, e in sorted(rigs['agents'].items()):
    print(' ', key, e.get('names'))
