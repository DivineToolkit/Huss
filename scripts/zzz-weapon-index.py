"""Adds each agent's weapon rig to crates/huss-zzz/src/zzz_rigs.json: the `<avatar>_Weapon_Model` Animator (the
agent's skeleton again, plus the weapon's bones under the hands) and the Blocks files holding it, so Huss pulls it
with the agent's rig and a mod's weapon follows the hands. An outfit without its own weapon uses its base's.

Input: assets.tsv (type<TAB>name<TAB>blk number for every Animator, Mesh and AnimationClip).

python scripts/zzz-weapon-index.py <assets.tsv>
"""
import collections, json, sys

path = 'crates/huss-zzz/src/zzz_rigs.json'
rigs = json.load(open(path))
anims = collections.defaultdict(set)
for line in open(sys.argv[1], encoding='utf-8'):
    t, n, b = line.rstrip('\n').split('\t')
    if t == 'Animator':
        anims[n].add(b)
n = 0
for name, e in rigs['agents'].items():
    for av in (e['avatar'], e.get('base')):
        if av and av + '_Weapon_Model' in anims:
            e['weapon'] = {'animator': av + '_Weapon_Model', 'blks': sorted(anims[av + '_Weapon_Model'])}
            n += 1
            break
    else:
        e.pop('weapon', None)
json.dump(rigs, open(path, 'w'), separators=(',', ':'), sort_keys=True)
print(n, 'of', len(rigs['agents']), 'agents have a weapon rig')
