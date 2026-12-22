"""Adds the game materials to crates/huss-zzz/src/zzz_rigs.json: for each agent, the game files (Blocks\\<n>.blk)
holding its materials (MAT_<Code>_*), and its light maps (<Code>_*_M) and the face shadow maps by PathID, so Huss
can read the game's own shading values for every agent from the user's install.

Input: the asset map(s) AnimeStudio writes for the game's Blocks folder (a few GB; read as a stream). One map may
list the materials and another the textures: give both.

python scripts/zzz-mat-index.py <zzz_map.json> [<more maps>...]
"""
import collections, json, re, sys

RX = re.compile(r'\{\s*"Name": "([^"]*)",\s*"Container": "[^"]*",\s*"Source": "[^"]*\\\\([0-9]+)\.blk",\s*"PathID": ([-0-9]+),\s*"Type": "(\w+)"')
SKIP = re.compile(r'_(UI|LOD\d|NPCFX|Shadow|Outline)(_|$)', re.I)

path = 'crates/huss-zzz/src/zzz_rigs.json'
rigs = json.load(open(path))
mats = collections.defaultdict(set)   # name -> blks
texs = {}                             # pathid -> (name, blk)
for src in sys.argv[1:]:
  buf = ''
  with open(src, encoding='utf-8') as f:
      while True:
          chunk = f.read(1 << 24)
          if not chunk:
              break
          buf += chunk
          last = 0
          for m in RX.finditer(buf):
              last = m.end()
              n, b, p, t = m.groups()
              if t == 'Material' and n.startswith('MAT_') and not SKIP.search(n):
                  mats[n].add(b)
              elif t == 'Texture2D' and (n.endswith('_M') or n.endswith('Face_Lightmap') or re.search(r'Face_Lightmap(_\d+)?$', n)):
                  texs.setdefault(p, (n, b))
          buf = buf[last:]

code = lambda a: re.sub(r'^Avatar_(Female|Male)_Size\d+_', '', a).split('_')[0]
for name, e in rigs['agents'].items():
    prefixes = {code(e['avatar'])}
    if e.get('base'):
        prefixes.add(code(e['base']))
    mine = {n: bs for n, bs in mats.items() if any(n.startswith(f'MAT_{p}_') for p in prefixes)}
    # few files: the Animator's own first, then whichever holds the most still needed
    need, pick = set(mine), collections.defaultdict(list)
    model = set(e['model'])
    while need:
        c = collections.Counter(b for n in need for b in mine[n])
        b = max(c, key=lambda x: (x in model, c[x], x))
        got = sorted(n for n in need if b in mine[n])
        pick[b] += got
        need -= set(got)
    e['materials'] = dict(pick)
    e['textures'] = {p: [n, b] for p, (n, b) in texs.items() if any(n.startswith(f'{q}_') for q in prefixes) or 'Face_Lightmap' in n}
    if not pick:
        print('no materials:', name)
json.dump(rigs, open(path, 'w'), separators=(',', ':'), sort_keys=True)
print(len(rigs['agents']), 'agents;', sum(len(e['materials']) for e in rigs['agents'].values()), 'material files')
