"""Joins each library agent (crates/huss-zzz/src/zzz_index.json, the asset repo's agents) to the zzz_rigs.json entry the
game really draws for it, by hash coverage: which entry's meshes produce the library agent's 3DMigoto buffer hashes.

Why: library outfits are named by the repo (JaneSummer, WiseCrane, BelleBrilliance...), the game by tag
(JaneDoe_Nocturne, Wise_Suibianguan, Belle_Stars...). A hand-written name map in zzz-rig-index.py fell back to the
base agent for 17 of them, which made those entries byte copies of the base. Hashes decide instead of names.

Rule (crates/huss-zzz/src/replay/table.rs `buffer_hash` and the build loop): for every copy of every mesh the
candidate entry names (its renderers and mesh assets in zzz_rigs.json, its rows in zzz_mesh_copies.json, its
renderers in zzz_prefabs.json), in both Blocks folders,
  ib       = crc(index data)  desc {bytes, DEFAULT, INDEX_BUFFER, 0}       (16- or 32-bit as table.rs decides)
  position = crc(stream data) desc {bytes, DEFAULT, 0x89, 0}  or, for blendshape meshes, no data {bytes, DYNAMIC, 1, WRITE}
  texcoord = crc(texcoord stream) desc {bytes, DEFAULT, 1, 0} (blendshape meshes: every channel widened to float32)
  blend    = crc(blend stream) desc {bytes, DEFAULT, 1, 0}
  draw     = no data, desc {verts * 40, DEFAULT, 0x19, 0}
hash = crc32c(crc32c(0, data), the 6 u32 of the desc). A library component counts as covered by an entry when one of
the entry's mesh copies produces the component's index buffer hash; the table also says how many of its other buffer
hashes the same copy reproduces, and whether the copy is the live one (the block the game's bundle index names).
A library agent needs the join when its best entry has another avatar than its own entry and covers more.

Inputs: the work dir of scripts/zzz-prefab-index.py (scan/*.meshes.tsv, win.tsv; run that first), the game folder
(read only), zzz_index.json, zzz_rigs.json, zzz_mesh_copies.json, zzz_prefabs.json.

  python scripts/zzz-outfit-join.py [--data <ZenlessZoneZero_Data>] [--work <dir>] [--write]

Writes <work>/outfit_join.json (the full coverage table) and, with --write:
  - scripts/zzz-outfit-join.json: library key -> the game codename its rig is (read by zzz-rig-index.py);
  - zzz_rigs.json: each joined library key gets the matched entry's fields (its own `names` kept);
  - zzz_mesh_copies.json: each joined library key gets the matched entry's rows.
"""
import argparse, collections, copy, glob, json, os, re, subprocess, sys, time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SRC = os.path.join(ROOT, 'crates', 'huss-zzz', 'src')
sys.path.insert(0, os.path.join(ROOT, 'scripts'))
DEFAULT_DATA = r'E:\SteamLibrary\steamapps\common\Zenless Zone Zero\games\ZenlessZoneZero Game\ZenlessZoneZero_Data'
KINDS = ('ib', 'position_vb', 'texcoord_vb', 'blend_vb', 'draw_vb')


def load(p):
    return json.load(open(p, encoding='utf-8'))


def run_hashes(data, work, jobs, procs):
    """hash (block key, CAB, pid) jobs, cached in <work>/hashes.tsv"""
    cache = os.path.join(work, 'hashes.tsv')
    have = {}
    if os.path.isfile(cache):
        for line in open(cache, encoding='utf-8'):
            q = line.rstrip('\n').split('\t')
            have[(q[0], q[1], q[2])] = q
    todo = sorted(set(jobs) - set(have))
    if todo:
        hdir = os.path.join(work, 'hash')
        os.makedirs(hdir, exist_ok=True)
        env = dict(os.environ)
        env['TEMP'] = env['TMP'] = os.path.join(work, 'tmp')
        env.setdefault('ZZZ_ASBASE', os.path.join(work, 'asbase'))
        n = max(1, min(procs, len(todo) // 50 + 1))
        ps = []
        for i in range(n):
            part = todo[i::n]
            jf = os.path.join(hdir, 'jobs%02d.tsv' % i)
            open(jf, 'w', encoding='utf-8').write(''.join('%s\t%s\t%s\n' % j for j in part))
            of = os.path.join(hdir, 'out%02d.tsv' % i)
            log = open(os.path.join(hdir, 'log%02d.txt' % i), 'w')
            ps.append((subprocess.Popen(['pwsh', '-NoProfile', '-File', os.path.join(ROOT, 'scripts', 'zzz-gamedata.ps1'), data, 'hashes',
                                         os.path.join(work, 'win.tsv'), jf, of], stdout=log, stderr=subprocess.STDOUT, env=env), of, log))
        t = time.time()
        for p, of, log in ps:
            p.wait()
            log.close()
            if p.returncode:
                sys.exit('hashes step failed, see ' + log.name)
            with open(cache, 'a', encoding='utf-8') as f:
                for line in open(of, encoding='utf-8'):
                    f.write(line)
                    q = line.rstrip('\n').split('\t')
                    have[(q[0], q[1], q[2])] = q
        print('hashed %d mesh copies in %.0f s' % (len(todo), time.time() - t))
    return have


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--data', default=os.environ.get('ZZZ_DATA', DEFAULT_DATA))
    ap.add_argument('--work', default='D:/HussWork-tmp/prefabidx/work')
    ap.add_argument('--procs', type=int, default=8)
    ap.add_argument('--write', action='store_true')
    a = ap.parse_args()
    rigs_doc = load(os.path.join(SRC, 'zzz_rigs.json'))
    rigs = rigs_doc['agents']
    copies_doc = load(os.path.join(SRC, 'zzz_mesh_copies.json'))
    lib = load(os.path.join(SRC, 'zzz_index.json'))['agents']
    pf_path = os.path.join(SRC, 'zzz_prefabs.json')
    prefabs = load(pf_path)['agents'] if os.path.isfile(pf_path) else {}
    win = {}
    for line in open(os.path.join(a.work, 'win.tsv'), encoding='utf-8'):
        c, k = line.rstrip('\n').split('\t')
        win[c] = k
    meshes = collections.defaultdict(list)  # name -> [(block key, cab, pid)]
    for f in glob.glob(os.path.join(a.work, 'scan', 'part*.meshes.tsv')):
        for line in open(f, encoding='utf-8', errors='replace'):
            q = line.rstrip('\n').split('\t')
            if len(q) >= 4:
                meshes[q[3]].append((q[0], q[1], q[2]))

    # each entry's mesh names: what it draws (its renderers and their mesh assets, non-optional copies, the runtime
    # prefab's renderers); optional rows (other meshes that merely share the name prefix) would let every outfit of
    # an agent cover every other one
    names = {}
    for e, r in rigs.items():
        n = set(r['meshes']) | {v.split('|', 1)[1] for v in r['meshes'].values() if '|' in v}
        n |= {x['a'] for x in copies_doc['agents'].get(e, []) if not x['opt']}
        n |= {x['mesh'] for x in prefabs.get(e, {}).get('renderers', []) if not x.get('lod')}
        names[e] = n
    # hash every copy of those names, and every mesh named with one of the entries' codename words (for the hashes
    # no entry covers: is there any mesh in the game that makes them?)
    words = {n.split('_')[0] for e in rigs for n in rigs[e]['meshes'] if '_' in n} - {'Avatar', 'SeparateMesh'}
    wrx = re.compile('|'.join(sorted((re.escape(w) for w in words), key=len, reverse=True)))
    want = set()
    for e, n in names.items():
        for x in n:
            want |= set(meshes.get(x, []))
    for x, cs in meshes.items():
        if wrx.search(x):
            want |= set(cs)
    hashed = run_hashes(a.data, a.work, want, a.procs)

    def rows_of(name):
        for c in meshes.get(name, []):
            q = hashed.get(c)
            if q and q[6] != '-':
                # key cab pid name verts subs ib pos pos_dyn tex tex_dyn blend draw note
                yield {'key': c[0], 'cab': c[1], 'pid': c[2], 'name': name, 'live': win.get(c[1]) == c[0],
                       'ib': q[6], 'position_vb': {q[7], q[8]} - {'-'}, 'texcoord_vb': {q[9], q[10]} - {'-'}, 'blend_vb': {q[11]} - {'-'}, 'draw_vb': {q[12]}}

    by_ib_all = collections.defaultdict(list)
    for x in meshes:
        for r in rows_of(x):
            by_ib_all[r['ib']].append(r)
    ent_rows = {e: [r for x in n for r in rows_of(x)] for e, n in names.items()}

    def cover(L, E):
        comps = lib[L]['components']
        out = []
        for c in comps:
            hits = [r for r in ent_rows[E] if r['ib'] == c['ib']]
            best = None
            for r in hits:
                full = sum(1 for k in KINDS[1:] if c.get(k) and c[k] in r[k])
                need = sum(1 for k in KINDS[1:] if c.get(k))
                cand = (full, r['live'], r)
                if best is None or cand[:2] > best[:2]:
                    best = cand
            out.append({'component': c['component_name'], 'ib': c['ib'], 'covered': bool(hits),
                        'other_hashes': '%d/%d' % (best[0], sum(1 for k in KINDS[1:] if c.get(k))) if best else None,
                        'mesh': best[2]['name'] if best else None, 'blk': best[2]['key'][2:] if best else None,
                        'live': best[2]['live'] if best else None})
        return out

    table = {}
    for L in sorted(lib):
        if L not in rigs:
            continue
        scores = []
        for E in rigs:
            cv = cover(L, E)
            n = sum(1 for x in cv if x['covered'])
            full = sum(1 for x in cv if x['covered'] and x['other_hashes'] and x['other_hashes'].split('/')[0] == x['other_hashes'].split('/')[1])
            # ties: an entry of the library agent's own family (its avatar, or an outfit whose base is that avatar)
            # first; Aria's battle prefabs hold both forms, so AriaIdol_* also covers AriaRobot_* meshes
            fam = rigs[E]['avatar'] == rigs[L]['avatar'] or rigs[E].get('base') == rigs[L]['avatar']
            scores.append((n, full, E == L, E, cv, fam))
        scores.sort(key=lambda s: (-s[0], -s[1], not s[5], not s[2], s[3]))
        n, full, _, E, cv, _ = scores[0]
        own = next(s for s in scores if s[3] == L)
        tie = [s[3] for s in scores if (s[0], s[1]) == (n, full)]
        need = rigs[E]['avatar'] != rigs[L]['avatar'] and n > own[0]
        # components no entry covers: any mesh in the game with that index buffer?
        for x in cv:
            if not x['covered']:
                x['elsewhere'] = sorted({'%s@%s%s' % (r['name'], r['key'], '' if r['live'] else ' (stale copy)') for r in by_ib_all.get(x['ib'], [])})
        table[L] = {'best': E, 'cover': '%d/%d' % (n, len(cv)), 'full': full, 'own_cover': '%d/%d' % (own[0], len(cv)),
                    'ties': tie, 'join': need, 'avatar': rigs[E]['avatar'], 'components': cv}
    json.dump(table, open(os.path.join(a.work, 'outfit_join.json'), 'w', encoding='utf-8'), indent=1)
    print('%-22s %-22s %-6s %-5s %-6s %s' % ('library', 'best entry', 'cover', 'full', 'own', 'join'))
    for L, t in table.items():
        print('%-22s %-22s %-6s %-5d %-6s %s%s' % (L, t['best'], t['cover'], t['full'], t['own_cover'], 'JOIN' if t['join'] else '',
                                                 '  ties: ' + ','.join(t['ties']) if len(t['ties']) > 1 else ''))
        for x in t['components']:
            if not x['covered'] or (t['join'] and x['other_hashes'] and x['other_hashes'].split('/')[0] != x['other_hashes'].split('/')[1]):
                print('     %s ib %s: %s' % (x['component'], x['ib'], ('covered by %s@%s, other hashes %s' % (x['mesh'], x['blk'], x['other_hashes'])) if x['covered'] else 'not covered; in the game: %s' % (x.get('elsewhere') or 'nowhere')))
    joined = {L: t for L, t in table.items() if t['join']}
    print('to join: %d %s' % (len(joined), sorted(joined)))
    if a.write:
        short = lambda av: re.sub(r'^Avatar_(Female|Male)_Size\d+_', '', av)
        # every library key -> the codename of the avatar its entry has after the join
        jmap = {L: short(rigs[t['best']]['avatar'] if t['join'] else rigs[L]['avatar']) for L, t in table.items()}
        json.dump(jmap, open(os.path.join(ROOT, 'scripts', 'zzz-outfit-join.json'), 'w', encoding='utf-8'), indent=1, sort_keys=True)
        for L, t in joined.items():
            new = copy.deepcopy(rigs[t['best']])
            if 'names' in rigs[L]:
                new['names'] = rigs[L]['names']
            rigs[L] = new
            copies_doc['agents'][L] = copy.deepcopy(copies_doc['agents'][t['best']])
        json.dump(rigs_doc, open(os.path.join(SRC, 'zzz_rigs.json'), 'w', encoding='utf-8'), separators=(',', ':'), sort_keys=True)
        json.dump(copies_doc, open(os.path.join(SRC, 'zzz_mesh_copies.json'), 'w', encoding='utf-8'), separators=(',', ':'), sort_keys=True)
        print('wrote zzz_rigs.json, zzz_mesh_copies.json (%d entries joined) and scripts/zzz-outfit-join.json' % len(joined))


if __name__ == '__main__':
    main()
