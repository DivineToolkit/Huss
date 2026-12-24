"""Adds to crates/huss-zzz/src/zzz_prefabs.json, per agent, "show": the renderers its agent-screen prefab
(`<avatar>_UI`) has on. That is how the game shows the agent out of combat: battle-only parts (Remielle's cannons and
floating weapons, Evelyn's weapons, effect meshes) are off there. An agent with no `_UI` prefab gets no
"show" (the battle prefab's own state stands).

Also "stage": the pieces the agent screen brings out although its prefab keeps their renderer off (Norma's mech seat):
a renderer the `_UI` prefab holds in an active GameObject with the renderer itself off, that skins on a branch of the
rig of its own (no renderer the screen shows hangs there: not a body part or an alternative of one), whose bind place
is away from the body, and that the agent screen's own clip ("Agent details") carries onto the body at full size above
the floor; with it, the renderers the battle prefab draws on the same branch. Read from `examples/rigpose.rs` output per agent (`--rigpose <dir>` holding `<agent>.txt`); agents with
no output there keep their earlier "stage".

Reads the prefab walk scripts/zzz-prefab-index.py leaves in its work dir (prefabs.tsv: every candidate prefab of every
agent, all suffixes, every embedded copy). The game's own copy is one its bundle's AssetBundle container lists (C
rows); when several are, they agree (checked here).

  python scripts/zzz-prefab-ui.py [--work D:/HussWork-tmp/prefabidx/work] [--rigpose <dir>]
"""
import argparse, collections, json, os, re, sys


def rigpose(path):
    """rigpose output -> ({mesh: [top branches]}, {pose: {mesh: (x0, x1, y0, y1, z0, z1)}})"""
    branches, boxes, pose = {}, {}, None
    for line in open(path, encoding='utf-8', errors='replace'):
        m = re.match(r'^mesh (\S+)\s.*\)\s+(.*)$', line.rstrip())
        if m:
            branches[m.group(1)] = [b.rsplit(' ', 1)[0] for b in m.group(2).split(', ') if b.strip()]
            continue
        m = re.match(r'^== (.*)', line)
        if m:
            pose = m.group(1).strip()
            boxes[pose] = {}
            continue
        m = re.match(r'^  (\S+)\s+x\s+(\S+)\.\.\s*(\S+) y\s+(\S+)\.\.\s*(\S+) z\s+(\S+)\.\.\s*(\S+)', line)
        if m and pose:
            boxes[pose][m.group(1)] = tuple(float(m.group(i)) for i in range(2, 8))
    return branches, boxes


def union(bs):
    bs = [b for b in bs if b]
    if not bs:
        return None
    return (min(b[0] for b in bs), max(b[1] for b in bs), min(b[2] for b in bs), max(b[3] for b in bs), min(b[4] for b in bs), max(b[5] for b in bs))


def overlaps(a, b):
    return a[0] <= b[1] and b[0] <= a[1] and a[2] <= b[3] and b[2] <= a[3] and a[4] <= b[5] and b[4] <= a[5]


def size(b):
    return max(b[1] - b[0], b[3] - b[2], b[5] - b[4])


def staged(held, show, branches, boxes):
    """the held-back renderers the agent-screen clip brings out (see the module note)"""
    bind, screen = boxes.get('bind', {}), boxes.get('Agent details', {})
    used = {b for r in show for b in branches.get(r, [])}
    # the body: the shown renderers on the branch most of them hang from (the agent's biped)
    tops = collections.Counter(branches[r][0] for r in show if branches.get(r))
    if not tops:
        return []
    main = tops.most_common(1)[0][0]
    body = [r for r in show if main in branches.get(r, [])]
    body_bind = union([bind.get(r) for r in body])
    body_screen = union([screen.get(r) for r in body])
    out = []
    for r in held:
        bb, sb, br = bind.get(r), screen.get(r), branches.get(r)
        if not (bb and sb and br and body_bind and body_screen):
            continue
        if any(b in used for b in br) or overlaps(bb, body_bind):
            continue
        if size(sb) >= 0.5 * size(bb) and sb[2] >= -1.0 and overlaps(sb, body_screen):
            out.append(r)
    return sorted(out)

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--work', default='D:/HussWork-tmp/prefabidx/work')
    ap.add_argument('--json', default=os.path.join(ROOT, 'crates', 'huss-zzz', 'src', 'zzz_prefabs.json'))
    ap.add_argument('--rigpose', default=None)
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
        # an active GameObject whose renderer is off (columns: GameObject active, renderer enabled)
        held = tuple(sorted(q[2] for q in rows if q[0] == 'R' and q[3] == '0' and len(q) > 10 and q[9] == '1' and q[10] == '0'))
        ui[agent].append((owned, p[3], on, held))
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
        rp = a.rigpose and os.path.join(a.rigpose, agent + '.txt')
        if rp and os.path.isfile(rp):
            e.pop('stage', None)
            branches, boxes = rigpose(rp)
            st = staged(owned[0][3], e['show'], branches, boxes)
            # what the battle prefab draws with a brought-out piece, on its branch, comes with it (Astra's staff's CD)
            on = {r['go'] for r in e['renderers'] if r.get('active')}
            tops = {branches[r][0] for r in st if branches.get(r)}
            st = sorted(set(st) | {r for r in owned[0][3] if r in on and branches.get(r) and branches[r][0] in tops})
            if st:
                e['stage'] = st
                print('stage', agent, st)
    json.dump(data, open(a.json, 'w', encoding='utf-8'), separators=(',', ':'), sort_keys=True)
    print('show lists for %d of %d agents' % (n, len(data['agents'])))


if __name__ == '__main__':
    main()
