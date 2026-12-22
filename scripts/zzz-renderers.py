"""Reads every agent's Animator from the game once and lists the renderers under it (the names its meshes are drawn
by: "NuoCha_Body_1" for Nicole, whose avatar is "Nostradamus"), for zzz-mesh-index.py.

python scripts/zzz-renderers.py <Blocks dir> <AnimeStudio.CLI.exe> <fbxtop.exe> <work dir> <out.json>
(fbxtop: cargo build -p huss-zzz --example fbxtop --release)
"""
import concurrent.futures as cf, json, os, shutil, subprocess, sys

blocks, studio, fbxtop, work, out_path = sys.argv[1:6]
rigs = json.load(open('crates/huss-zzz/src/zzz_rigs.json', encoding='utf-8'))['agents']
done = json.load(open(out_path, encoding='utf-8')) if os.path.exists(out_path) else {}


def one(key):
    e = rigs[key]
    d = os.path.join(work, key)
    inp, out = os.path.join(d, 'in'), os.path.join(d, 'out')
    shutil.rmtree(d, ignore_errors=True)
    os.makedirs(inp)
    for b in e['model']:
        shutil.copy(os.path.join(blocks, b + '.blk'), inp)
    subprocess.run([studio, inp, out, '--game', 'ZZZ', '--types', 'Animator', '--names', f"^{e['avatar']}_Model$"],
                   capture_output=True, creationflags=0x08000000)
    fbx = [os.path.join(r, f) for r, _, fs in os.walk(out) for f in fs if f.lower().endswith('.fbx')]
    if not fbx:
        return key, None
    txt = subprocess.run([fbxtop, fbx[0]], capture_output=True, text=True, errors='replace').stdout
    names = [l.split()[0] for l in txt.splitlines() if l.startswith('  ') and l.split()[1:2] != ['Mesh'] or (l.startswith('  ') and 'Mesh' in l.split()[1:2])]
    shutil.rmtree(d, ignore_errors=True)
    return key, sorted(set(names))


todo = [k for k in rigs if k not in done]
with cf.ThreadPoolExecutor(6) as ex:
    for i, (k, names) in enumerate(ex.map(one, todo)):
        done[k] = names
        print(i, k, None if names is None else len(names), flush=True)
        json.dump(done, open(out_path, 'w', encoding='utf-8'), indent=0, sort_keys=True)
