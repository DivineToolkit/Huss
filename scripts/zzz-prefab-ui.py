"""Adds to crates/huss-zzz/src/zzz_prefabs.json, per agent, "show": the renderers its agent-screen prefab
(`<avatar>_UI`) has on. That is how the game shows the agent out of combat: battle-only parts (Remielle's cannons and
floating weapons, Astra's and Evelyn's weapons, effect meshes) are off there. An agent with no `_UI` prefab gets no
"show" (the battle prefab's own state stands).

Reads the prefab walk scripts/zzz-prefab-index.py leaves in its work dir (prefabs.tsv: every candidate prefab of every
agent, all suffixes, every embedded copy). The game's own copy is one its bundle's AssetBundle container lists (C
rows); when several are, they agree (checked here).

  python scripts/zzz-prefab-ui.py [--work D:/HussWork-tmp/prefabidx/work]
"""
import argparse, collections, json, os, sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--work', default='D:/HussWork-tmp/prefabidx/work')
    ap.add_argument('--json', default=os.path.join(ROOT, 'crates', 'huss-zzz', 'src', 'zzz_prefabs.json'))
    a = ap.parse_args()
    walk = collections.defaultdict(list)
    for line in open(os.path.join(a.work, 'prefabs.tsv'), encoding='utf-8'):
        q = line.rstrip('\n').split('\t')
        if len(q) > 1:
            walk[q[1]].append(q)
    ui = collections.defaultdict(list)
    for k, rows in walk.items():
        agent = k.rsplit('#', 1)[0]
        p = next((q for q in rows if q[0] == 'P'), None)
        if not p or not p[2].endswith('_UI'):
            continue
        owned = any(q[0] == 'C' for q in rows)
        on = tuple(sorted(q[2] for q in rows if q[0] == 'R' and q[3] == '1'))
        ui[agent].append((owned, p[3], on))
    data = json.load(open(a.json, encoding='utf-8'))
    n = 0
    for agent, e in data['agents'].items():
        e.pop('show', None)
        cands = ui.get(agent)
        if not cands:
            print('no _UI prefab:', agent)
            continue
        owned = [c for c in cands if c[0]] or cands
        if len({c[2] for c in owned}) > 1:
            print('copies disagree, first by block taken:', agent, file=sys.stderr)
        owned.sort(key=lambda c: c[1])
        e['show'] = list(owned[0][2])
        n += 1
    json.dump(data, open(a.json, 'w', encoding='utf-8'), separators=(',', ':'), sort_keys=True)
    print('show lists for %d of %d agents' % (n, len(data['agents'])))


if __name__ == '__main__':
    main()
