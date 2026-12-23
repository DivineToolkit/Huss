"""Builds crates/huss-zzz/src/zzz_prefabs.json: for every agent in zzz_rigs.json, the game's runtime prefab and what it
really draws: each renderer GameObject, whether it is active, the exact Mesh copy (block + PathID) and the materials it
binds, and every texture those materials reference, all resolved to the block the running game reads.

Why: the game ships several copies of most meshes and materials (prefab, LOD, SeparateMesh, UI and cutscene copies, and
patches), and the `<avatar>_Model` prefab zzz_rigs.json reads is not the one the game draws in battle. The runtime
prefab is `Avatar_<Sex>_Size<N>_<Tag>` (no suffix; newer agents use their own `_Avatar`, so prefabs are matched by
name, not by m_Avatar); Wise and Belle only have `_Fighting` / `_MainCity` / `_UI` variants (order: '', _Fighting,
_MainCity, _UI, _Model). An outfit entry gets its outfit's prefab. The same prefab is embedded in many bundles; the
game's copy is the one whose AssetBundle m_Container lists it, and that copy always wins.

Meshes: in the game's prefab copies SkinnedMeshRenderer.m_Mesh is null. Each renderer GameObject has a NapLodController
holding the LOD mesh asset paths; LOD0 is loaded by path (path -> ContainerId -> bundle index -> CAB -> container ->
PathID). Extra output fields beyond the base schema: "variant" (which prefab suffix was used) and "lod": true on
`*_LOD<n>` renderers.

Which copy: the game's own bundle index (NapAssetBundleIndexAsset in the "Res" and "Data" blocks present in both
folders) lists the (block, offset) of every bundle; the copy of a serialized file (CAB) at that place wins. Unindexed
CABs fall back to Persistent/Blocks, then a StreamingAssets block listed in res_version_persist, then any copy.
Blocks in a sub-folder are written "Data/<n>".

Inputs:
  - the game's ZenlessZoneZero_Data folder (read only; default: the Steam path below, or $ZZZ_DATA / --data)
  - crates/huss-zzz/src/zzz_rigs.json (agent -> avatar)
  - AnimeStudio (installed by Huss) + PowerShell 7, driven through scripts/zzz-gamedata.ps1 / zzz-gamedata.cs
Cache: --work <dir> (default D:/HussWork-tmp/prefabidx/work): the per-block scan (CABs, Animators, Meshes of all
~11300 blocks, about 2 minutes over 8 processes), reused while the block listing is unchanged.

  python scripts/zzz-prefab-index.py [--data <ZenlessZoneZero_Data>] [--work <dir>] [--procs 8]

Also writes into the work dir: win.tsv (CAB -> winning block), prefabs.tsv (raw walk), choice.tsv (agent -> prefab,
with candidates), which scripts/zzz-outfit-join.py and the checks reuse.
"""
import argparse, collections, json, os, re, subprocess, sys, time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
PS1 = os.path.join(ROOT, 'scripts', 'zzz-gamedata.ps1')
DEFAULT_DATA = r'E:\SteamLibrary\steamapps\common\Zenless Zone Zero\games\ZenlessZoneZero Game\ZenlessZoneZero_Data'


def blocks(data):
    """block key -> size, for both folders"""
    out = {}
    for tag, sub in (('P', 'Persistent/Blocks'), ('S', 'StreamingAssets/Blocks')):
        root = os.path.join(data, sub)
        for dp, _, fs in os.walk(root):
            for f in fs:
                if f.endswith('.blk'):
                    rel = os.path.relpath(os.path.join(dp, f), root)[:-4].replace('\\', '/')
                    out[tag + '/' + rel] = os.path.getsize(os.path.join(dp, f))
    return out


def listed(data):
    """block rel names the live version lists name ('Blocks/<rel>.blk')"""
    out = set()
    for f in ('res_version_persist', 'data_version_persist', 'silence_version_persist'):
        p = os.path.join(data, 'Persistent', f)
        if os.path.isfile(p):
            for e in json.load(open(p, encoding='utf-8'))['files']:
                n = e['remoteName']
                if n.startswith('Blocks/') and n.endswith('.blk'):
                    out.add(n[7:-4])
    return out


def run_parallel(data, mode, jobs, work, args_for, procs):
    """jobs: list of per-process argument tuples; runs zzz-gamedata.ps1 <mode> for each, procs at a time"""
    env = dict(os.environ)
    tmp = os.path.join(work, 'tmp')
    os.makedirs(tmp, exist_ok=True)
    env['TEMP'] = env['TMP'] = tmp
    env.setdefault('ZZZ_ASBASE', os.path.join(work, 'asbase'))
    running, queue = [], list(jobs)
    while queue or running:
        while queue and len(running) < procs:
            j = queue.pop(0)
            log = open(os.path.join(work, 'log_%s_%d.txt' % (mode, len(jobs) - len(queue))), 'w')
            p = subprocess.Popen(['pwsh', '-NoProfile', '-File', PS1, data, mode] + list(args_for(j)), stdout=log, stderr=subprocess.STDOUT, env=env)
            running.append((p, log))
        time.sleep(0.5)
        for p, log in list(running):
            if p.poll() is not None:
                log.close()
                running.remove((p, log))
                if p.returncode:
                    sys.exit('%s step failed (exit %d), see %s' % (mode, p.returncode, log.name))


def scan(data, work, procs):
    bl = blocks(data)
    sdir = os.path.join(work, 'scan')
    os.makedirs(sdir, exist_ok=True)
    stamp = json.dumps(sorted(bl.items()))
    meta = os.path.join(sdir, 'blocks.json')
    if os.path.isfile(meta) and open(meta).read() == stamp and os.path.isfile(os.path.join(sdir, 'done')):
        print('scan: cached,', len(bl), 'blocks')
    else:
        for f in os.listdir(sdir):
            os.remove(os.path.join(sdir, f))
        # balance by size
        parts = [[] for _ in range(procs * 2)]
        sizes = [0] * len(parts)
        for k, s in sorted(bl.items(), key=lambda x: -x[1]):
            i = sizes.index(min(sizes))
            parts[i].append(k)
            sizes[i] += s
        jobs = []
        for i, p in enumerate(parts):
            lf = os.path.join(sdir, 'part%02d.txt' % i)
            open(lf, 'w').write('\n'.join(sorted(p)) + '\n')
            jobs.append((lf, os.path.join(sdir, 'part%02d' % i)))
        t = time.time()
        run_parallel(data, 'scan', jobs, work, lambda j: j, procs)
        print('scan: %d blocks in %.0f s' % (len(bl), time.time() - t))
        open(meta, 'w').write(stamp)
        open(os.path.join(sdir, 'done'), 'w').write('ok')
    rows = collections.defaultdict(list)
    for f in sorted(os.listdir(sdir)):
        m = re.match(r'part\d+\.(cabs|anims|meshes|index|errors)\.tsv$', f)
        if m:
            for line in open(os.path.join(sdir, f), encoding='utf-8', errors='replace'):
                if line.strip():
                    rows[m.group(1)].append(line.rstrip('\n').split('\t'))
    return bl, rows


def read_index(path, folder_of):
    """the game's NapAssetBundleIndexAsset dump -> blocks, set of (block key, bundle offset) the game reads, and
    asset path hash -> (block key, bundle offset)"""
    blocks, bundles, out, assets = {}, {}, set(), {}
    for line in open(path, encoding='utf-8'):
        q = line.split()
        if q[0] == 'B':
            blocks[int(q[1])] = q[2]
        elif q[0] == 'K':
            name = blocks.get(int(q[4]))
            key = folder_of(name) if name else None
            if key:
                out.add((key, int(q[5])))
                bundles[int(q[1])] = (key, int(q[5]))
        elif q[0] == 'A' and int(q[2]) in bundles:
            assets[q[1]] = bundles[int(q[2])]
    return blocks, out, assets


def winners(bl, cabs, live, indexed):
    """CAB -> winning block key.
    1. the copy at a (block, offset) the game's bundle index lists (the index lives in the Persistent copy of the
       Res / Data index blocks, so it already says Persistent-or-StreamingAssets);
    2. otherwise Persistent first, then a StreamingAssets block the live list names, then any."""
    where = collections.defaultdict(list)
    for key, cab, _, off in cabs:
        where[cab].append((key, int(off)))

    def rank(ko):
        k, off = ko
        return (0 if ko in indexed else 1, 0 if k.startswith('P/') else 1 if k[2:] in live else 2, k)

    win, amb, how, fallback = {}, [], collections.Counter(), set()
    for cab, ks in where.items():
        ks = sorted(set(ks), key=rank)
        win[cab] = ks[0][0]
        r0 = rank(ks[0])
        how[('index' if r0[0] == 0 else 'fallback') + ('/single' if len(ks) == 1 else '/multi')] += 1
        if r0[0]:
            fallback.add(cab)
        if len(ks) > 1 and rank(ks[1])[:2] == r0[:2]:
            amb.append((cab, [k for k, _ in ks]))
    return win, {c: [k for k, _ in v] for c, v in where.items()}, amb, how, fallback


def norm(s):
    return re.sub(r'[^a-z0-9]', '', s.lower())


SUFFIX_ORDER = ['', '_Fighting', '_MainCity', '_UI', '_Model']


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--data', default=os.environ.get('ZZZ_DATA', DEFAULT_DATA))
    ap.add_argument('--work', default='D:/HussWork-tmp/prefabidx/work')
    ap.add_argument('--procs', type=int, default=8)
    ap.add_argument('--out', default=os.path.join(ROOT, 'crates', 'huss-zzz', 'src', 'zzz_prefabs.json'))
    a = ap.parse_args()
    t0 = time.time()
    os.makedirs(a.work, exist_ok=True)
    bl, rows = scan(a.data, a.work, a.procs)
    if rows['errors']:
        print('scan errors:', len(rows['errors']), rows['errors'][:5])
    live = listed(a.data)
    # the game's bundle indexes (Res for Blocks/, Data for Blocks/Data/); each sits in a block that has a Persistent
    # copy, and that copy is the live one
    idx_rows = [r for r in rows['index']]
    print('bundle index objects:', [(r[0], r[3]) for r in idx_rows])
    indexed, asset_at = set(), {}
    for key, cab, pid, name, _ in idx_rows:
        if not key.startswith('P/') and any(r[1] == cab and r[0].startswith('P/') for r in idx_rows):
            continue  # the StreamingAssets copy of a patched index
        dump = os.path.join(a.work, 'index_%s.tsv' % name)
        run_parallel(a.data, 'napindex', [('%s|%s|%s' % (key, cab, pid), dump)], a.work, lambda j: j, 1)
        sub = 'Data/' if key[2:].startswith('Data/') else ''

        def folder_of(n, sub=sub):
            for k in ('P/' + sub + n, 'S/' + sub + n):
                if k in bl:
                    return k
            return None
        blocks_i, ix, assets_i = read_index(dump, folder_of)
        asset_at.update(assets_i)
        miss = [n for n in blocks_i.values() if not folder_of(n)]
        print('index %s (%s): %d blocks (%d not on disk), %d bundles found on disk, %d asset paths' % (name, key, len(blocks_i), len(miss), len(ix), len(assets_i)))
        indexed |= ix
    win, where, amb, how, fallback = winners(bl, rows['cabs'], live, indexed)
    with open(os.path.join(a.work, 'win.tsv'), 'w', encoding='utf-8') as f:
        for cab, k in sorted(win.items()):
            f.write(cab + '\t' + k + '\n')
    nboth = sum(1 for ks in where.values() if any(k.startswith('P/') for k in ks) and any(k.startswith('S/') for k in ks))
    print('CABs %d, in both folders %d, ambiguous after the rule %d; how chosen: %s' % (len(where), nboth, len(amb), dict(how)))
    json.dump({'ambiguous': amb[:2000], 'n_ambiguous': len(amb)}, open(os.path.join(a.work, 'ambiguous.json'), 'w'), indent=0)
    # asset path hash -> the CAB at that (block, offset): how the game finds a mesh a NapLodController names by path
    cab_at = {(key, int(off)): cab for key, cab, _, off in rows['cabs']}
    npath = 0
    with open(os.path.join(a.work, 'paths.tsv'), 'w', encoding='utf-8') as f:
        for h, ko in asset_at.items():
            if ko in cab_at:
                f.write('%s\t%s\t%s\n' % (h, ko[0], cab_at[ko]))
                npath += 1
    print('asset paths placed: %d of %d' % (npath, len(asset_at)))

    rigs = json.load(open(os.path.join(ROOT, 'crates', 'huss-zzz', 'src', 'zzz_rigs.json'), encoding='utf-8'))['agents']
    # Animators by GameObject name: [(block, cab, pid, avatar cab, avatar pid, go pid)], each CAB from its winning
    # block only
    anims = collections.defaultdict(list)
    for key, cab, pid, name, acab, apid, gpid in rows['anims']:
        if win.get(cab) == key:
            anims[name].append((key, cab, pid, acab, apid, gpid))
    by_norm = collections.defaultdict(list)
    for name in anims:
        by_norm[norm(name)].append(name)
    # The runtime prefab is named after the avatar (underscores may differ: Unagi_Blossom -> UnagiBlossom) plus a
    # suffix: none (battle), _Fighting, _MainCity, _UI, _Model. Older agents' battle prefabs share m_Avatar with
    # <avatar>_Model; newer ones (Sigrid, Severian, Sunbringer, Robin, Aria...) carry their own <name>_Avatar, so the
    # shared avatar is recorded as a check, not required. The same prefab is embedded in many bundles; the game's
    # own copy is decided after the walk: the bundle whose AssetBundle container lists the prefab.
    choice = {}
    clog = []
    for agent, e in sorted(rigs.items()):
        av = e['avatar']
        model_av = {(x[3], x[4]) for x in anims.get(av + '_Model', []) if x[3] != '-'}
        cands = []
        for si, suf in enumerate(SUFFIX_ORDER):
            for name in by_norm.get(norm(av + suf), []):
                if suf and not name.endswith(suf):
                    continue
                for x in anims[name]:
                    if x[3] == '-':
                        continue  # helper Animators (<name>_Transform) carry no avatar
                    cands.append((si, name, x, (x[3], x[4]) in model_av))
        if not cands:
            clog.append((agent, 'no prefab named after', av))
            continue
        cands.sort(key=lambda c: (c[0], c[1], c[2][0], c[2][1]))
        best = [c for c in cands if c[0] == cands[0][0]]
        choice[agent] = (cands[0], best, cands)
    with open(os.path.join(a.work, 'choice.tsv'), 'w', encoding='utf-8') as f:
        for agent, (c, best, cands) in sorted(choice.items()):
            f.write('\t'.join([agent, c[1], c[2][0], c[2][1], c[2][5], str(len(best)), str(sum(1 for x in best if x[3])), ';'.join(sorted({x[1] for x in cands}))]) + '\n')
    print('prefab chosen for %d of %d agents' % (len(choice), len(rigs)), clog)
    if os.environ.get('ZZZ_STOP_AFTER_CHOICE'):
        return
    # walk every candidate prefab (all suffixes, every embedded copy); assemble() picks the container-owned one
    jobs = []
    for agent, (c, best, cands) in sorted(choice.items()):
        for i, b in enumerate(cands):
            jobs.append('%s#%d\t%s\t%s\t%s' % (agent, i, b[2][0], b[2][1], b[2][5]))
    pdir = os.path.join(a.work, 'prefabs')
    os.makedirs(pdir, exist_ok=True)
    nparts = max(1, min(a.procs, len(jobs)))
    pj = []
    for i in range(nparts):
        jf = os.path.join(pdir, 'jobs%02d.tsv' % i)
        open(jf, 'w', encoding='utf-8').write('\n'.join(jobs[i::nparts]) + '\n')
        pj.append((os.path.join(a.work, 'win.tsv'), jf, os.path.join(pdir, 'out%02d.tsv' % i), os.path.join(a.work, 'paths.tsv')))
    t = time.time()
    run_parallel(a.data, 'prefabs', pj, a.work, lambda j: j, a.procs)
    print('prefab walk: %d prefabs in %.0f s' % (len(jobs), time.time() - t))
    walk = collections.defaultdict(list)
    for _, _, of, _ in pj:
        for line in open(of, encoding='utf-8'):
            q = line.rstrip('\n').split('\t')
            if len(q) > 1:
                walk[q[1]].append(q)
    with open(os.path.join(a.work, 'prefabs.tsv'), 'w', encoding='utf-8') as f:
        for k in sorted(walk):
            for q in walk[k]:
                f.write('\t'.join(q) + '\n')
    assemble(a, rigs, choice, walk, bl, live, win, amb, fallback)
    print('total %.0f s' % (time.time() - t0))


def parse_walk(rows):
    """one prefab's walk (zzz-gamedata.cs Prefabs lines) -> dict"""
    p = {'renderers': [], 'texprops': [], 'unresolved': [], 'container': [], 'n_container': 0}
    last = None
    for q in rows:
        k = q[0]
        if k == 'P':
            p['prefab'], p['blk'], p['cab'] = q[2], q[3], q[4]
        elif k == 'C':
            p['container'].append(q[2])
        elif k == 'N':
            p['n_container'] = int(q[2])
        elif k == 'R':
            last = {'go': q[2], 'active': q[3] == '1', 'static': q[4] == '1', 'mesh': q[5], 'mesh_blk': q[6], 'mesh_pid': q[7],
                    'path': q[8], 'go_active': q[9] == '1', 'enabled': q[10] == '1', 'cab': q[11], 'src': q[12], 'lod_path': q[13], 'materials': []}
            p['renderers'].append(last)
        elif k == 'M':
            last['materials'].append({'name': q[4], 'blk': q[5], 'pid': q[6]})
            if len(q) > 7:
                p.setdefault('cabs', set()).add(q[7])
        elif k == 'T':
            # pid, name, blk, material, property, class id, material blk, material pid
            p['texprops'].append(dict(pid=q[2], name=q[3], blk=q[4], mat=q[5], prop=q[6], cid=q[7], mblk=q[8], mpid=q[9], cab=q[10]))
        elif k == 'U':
            p['unresolved'].append(q[2] + ': ' + q[3])
    return p


CHAR_MAT = re.compile(r'^MAT_', re.I)
LOD = re.compile(r'_LOD\d+$')


def signature(w):
    return sorted((r['go'], r['active'], r['mesh_blk'], r['mesh_pid'], tuple(m['pid'] for m in r['materials'])) for r in w['renderers'])


def assemble(a, rigs, choice, walk, bl, live, win, amb, fallback):
    agents, notes, picks = {}, [], []
    amb_cabs = {c for c, _ in amb}
    all_cabs = set()
    for agent, (c, best, cands) in sorted(choice.items()):
        ws = [(i, parse_walk(walk.get('%s#%d' % (agent, i), []))) for i in range(len(cands))]
        ws = [(i, w) for i, w in ws if 'prefab' in w]
        if not ws:
            notes.append((agent, 'walk failed: ' + '; '.join(q[3] for i in range(len(cands)) for q in walk.get('%s#%d' % (agent, i), []) if q[0] == 'U')[:300]))
            continue
        # The prefab is embedded in many bundles. The game's own copy is the one its bundle lists in the AssetBundle
        # container (an implicitly pulled-in copy is not listed); then: shares m_Avatar with <avatar>_Model, most
        # active character renderers, fewest unresolved PPtrs, block order.
        def key(iw):
            i, w = iw
            act = sum(1 for r in w['renderers'] if r['active'] and not r['static'])
            return (0 if w['container'] else 1, cands[i][0], 0 if cands[i][3] else 1, -act, len(w['unresolved']), cands[i][2][0], cands[i][2][1])
        ws.sort(key=key)
        i, w = ws[0]
        owned = [x for x in ws if x[1]['container'] and cands[x[0]][1] == w['prefab']]
        same = sum(1 for _, x in ws[1:] if signature(x) == signature(w))
        owned_diff = sum(1 for _, x in owned[1:] if signature(x) != signature(w))
        ws_same = [x for x in ws if cands[x[0]][1] == w['prefab']]
        same = sum(1 for _, x in ws_same[1:] if signature(x) == signature(w))
        picks.append((agent, w['prefab'], w['blk'], len(ws_same), len(owned), same, owned_diff, cands[i][3], ';'.join(w['container'])))
        rs = []
        for r in w['renderers']:
            if r['static'] and not any(CHAR_MAT.match(m['name']) for m in r['materials']):
                continue  # a MeshRenderer counts only when it carries a character material
            o = {'go': r['go'], 'active': r['active'], 'mesh': r['mesh'], 'mesh_blk': r['mesh_blk'], 'mesh_pid': r['mesh_pid'], 'materials': r['materials']}
            if r['static']:
                o['static'] = True
            if LOD.search(r['go']):
                o['lod'] = True  # a LODGroup level (whole body merged), drawn only far away
            rs.append(o)
        kept = {(m['blk'], m['pid']) for r in rs for m in r['materials']}
        tex = {}
        for t in w['texprops']:
            if (t['mblk'], t['mpid']) in kept:
                if t['pid'] in tex and tex[t['pid']] != [t['name'], t['blk']]:
                    notes.append((agent, 'texture PathID %s names two textures' % t['pid']))
                tex[t['pid']] = [t['name'], t['blk']]
        ent = {'prefab': w['prefab'], 'blk': w['blk'], 'variant': SUFFIX_ORDER[cands[i][0]] or 'battle', 'renderers': rs, 'textures': tex}
        if w['unresolved']:
            ent['unresolved'] = sorted(set(w['unresolved']))
        cabs = {w['cab']} | {r['cab'] for r in w['renderers']} | w.get('cabs', set()) | {t['cab'] for t in w['texprops']}
        all_cabs |= cabs
        if cabs & amb_cabs:
            notes.append((agent, 'uses CABs with two equally ranked copies: %s' % sorted(cabs & amb_cabs)))
        agents[agent] = ent
    with open(os.path.join(a.work, 'picks.tsv'), 'w', encoding='utf-8') as f:
        f.write('agent\tprefab\tblk\tcopies\tcontainer_owned\tidentical_to_pick\towned_but_different\tshares_model_avatar\tcontainer\n')
        for p in picks:
            f.write('\t'.join(map(str, p)) + '\n')
    used = set()
    for e in agents.values():
        used.add(e['blk'])
        for r in e['renderers']:
            used.add(r['mesh_blk'])
            used |= {m['blk'] for m in r['materials']}
        used |= {t[1] for t in e['textures'].values()}
    used.discard('-')
    persist = sorted(k[2:] for k in bl if k.startswith('P/'))
    # a block number in both folders is read from Persistent; a CAB that wins in the StreamingAssets copy of such a
    # block would be read from the wrong file
    clash = [cab for cab, k in win.items() if k.startswith('S/') and ('P/' + k[2:]) in bl]
    if clash:
        notes.append(('*', '%d CABs win in the StreamingAssets copy of a block that Persistent also has: %s' % (len(clash), clash[:5])))
    all_cabs.discard('-')
    print('CABs the agents use: %d; resolved by the game index: %d; by the folder fallback: %d %s' % (len(all_cabs), len(all_cabs - fallback), len(all_cabs & fallback), sorted(all_cabs & fallback)[:10]))
    rev = open(os.path.join(a.data, 'Persistent', 'res_revision')).read().strip()
    out = {'version': 1, 'revision': rev, 'persist': persist, 'agents': agents}
    json.dump(out, open(a.out, 'w', encoding='utf-8'), separators=(',', ':'), sort_keys=True)
    print('wrote', a.out, len(agents), 'agents;', len(persist), 'persist blocks,', len(used & set(persist)), 'of them used by agents')
    for n in notes:
        print('note:', *n)
    print('missing agents:', sorted(set(rigs) - set(agents)))


if __name__ == '__main__':
    main()
