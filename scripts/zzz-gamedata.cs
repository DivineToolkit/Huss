// Reads Zenless Zone Zero's Blocks files in place (read only) through AnimeStudio's library, for the offline indexes
// zzz_prefabs.json (scripts/zzz-prefab-index.py) and the outfit join (scripts/zzz-outfit-join.py). Compiled at run
// time by scripts/zzz-gamedata.ps1, which documents the modes. Writes only TSV lines of names, block numbers, PathIDs,
// flags and hashes; never game file contents.
//
// Blocks are opened with AssetsManager.SkipProcess, which reads every serialized file's (CAB's) header and object
// table but builds no objects; objects are then built one at a time on demand, so a whole block costs little.
// PPtrs are resolved by hand: file id -> the CAB named in the source file's externals -> the block that wins for that
// CAB (Persistent/Blocks over StreamingAssets/Blocks, see zzz-prefab-index.py) -> the object with that PathID.
using System; using System.IO; using System.Linq; using System.Text; using System.Collections.Generic;
using System.Runtime.Intrinsics.X86; using AnimeStudio;

public static class ZG {
  public static Game game = GameManager.GetGame("ZZZ");

  // ---------------------------------------------------------------- blocks
  // block key: "P/<rel>" (Persistent/Blocks) or "S/<rel>" (StreamingAssets/Blocks); rel "123" or "Data/123"
  public static string PRoot, SRoot;
  public static string PathOf(string key) {
    var root = key.StartsWith("P/") ? PRoot : SRoot;
    return Path.Combine(root, key.Substring(2).Replace('/', Path.DirectorySeparatorChar) + ".blk");
  }
  static readonly Dictionary<string, AssetsManager> ams = new Dictionary<string, AssetsManager>();
  static readonly Dictionary<string, Dictionary<string, SerializedFile>> cabsOf = new Dictionary<string, Dictionary<string, SerializedFile>>();
  static readonly Dictionary<SerializedFile, Dictionary<long, ObjectInfo>> infos = new Dictionary<SerializedFile, Dictionary<long, ObjectInfo>>();
  static readonly Dictionary<SerializedFile, string> keyOf = new Dictionary<SerializedFile, string>();
  static readonly LinkedList<string> lru = new LinkedList<string>();
  public static int MaxOpen = 64;

  public static Dictionary<string, SerializedFile> Open(string key) {
    Dictionary<string, SerializedFile> d;
    if (cabsOf.TryGetValue(key, out d)) { lru.Remove(key); lru.AddFirst(key); return d; }
    var am = new AssetsManager(); am.Game = game; am.Silent = true; am.SkipProcess = true;
    am.LoadFiles(new[] { PathOf(key) });
    d = new Dictionary<string, SerializedFile>();
    foreach (var sf in am.assetsFileList) {
      d[sf.fileName.ToLowerInvariant()] = sf;
      var m = new Dictionary<long, ObjectInfo>();
      foreach (var oi in sf.m_Objects) m[oi.m_PathID] = oi;
      infos[sf] = m; keyOf[sf] = key;
    }
    ams[key] = am; cabsOf[key] = d; lru.AddFirst(key);
    while (lru.Count > MaxOpen) {
      var old = lru.Last.Value; lru.RemoveLast();
      foreach (var sf in cabsOf[old].Values) { infos.Remove(sf); keyOf.Remove(sf); }
      cabsOf.Remove(old); ams[old].Clear(); ams.Remove(old);
      objCache.Clear(); containers.Clear(); scriptNames.Clear();
    }
    return d;
  }
  public static void CloseAll() { foreach (var am in ams.Values) am.Clear(); ams.Clear(); cabsOf.Clear(); infos.Clear(); keyOf.Clear(); lru.Clear(); objCache.Clear(); containers.Clear(); scriptNames.Clear(); }
  public static string KeyOf(SerializedFile sf) { return keyOf[sf]; }

  // ---------------------------------------------------------------- objects
  static readonly Dictionary<Tuple<SerializedFile, long>, AnimeStudio.Object> objCache = new Dictionary<Tuple<SerializedFile, long>, AnimeStudio.Object>();
  public static ObjectReader Reader(SerializedFile sf, ObjectInfo oi) { return new ObjectReader(sf.reader, sf, oi, game); }
  public static ObjectInfo Info(SerializedFile sf, long pid) { ObjectInfo oi; return infos[sf].TryGetValue(pid, out oi) ? oi : null; }
  public static AnimeStudio.Object Build(SerializedFile sf, long pid) {
    var k = Tuple.Create(sf, pid);
    AnimeStudio.Object o;
    if (objCache.TryGetValue(k, out o)) return o;
    var oi = Info(sf, pid); if (oi == null) return null;
    var r = Reader(sf, oi);
    switch (oi.classID) {
      case 1: o = new GameObject(r); break;
      case 4: o = new Transform(r); break;
      case 224: o = new RectTransform(r); break;
      case 21: o = new Material(r); break;
      case 23: o = new MeshRenderer(r); break;
      case 33: o = new MeshFilter(r); break;
      case 43: o = new Mesh(r); break;
      case 95: o = new Animator(r); break;
      case 137: o = new SkinnedMeshRenderer(r); break;
      default: o = null; break;
    }
    if (o != null) objCache[k] = o;
    return o;
  }
  // m_Name of a NamedObject (Mesh, Material, Texture2D...) without building it
  public static string Name(SerializedFile sf, ObjectInfo oi) {
    var r = Reader(sf, oi); r.Reset();
    try { return r.ReadAlignedString(); } catch { return "?"; }
  }
  public static byte[] Raw(SerializedFile sf, ObjectInfo oi) { var r = Reader(sf, oi); r.Reset(); return r.ReadBytes((int)oi.byteSize); }

  // CAB a PPtr points into (lower case), from the file that holds the PPtr
  public static string CabOf(SerializedFile sf, int fileID) {
    if (fileID == 0) return sf.fileName.ToLowerInvariant();
    if (fileID - 1 >= sf.m_Externals.Count) return null;
    return sf.m_Externals[fileID - 1].fileName.ToLowerInvariant();
  }

  public static Dictionary<string, string> Win = new Dictionary<string, string>(); // cab -> winning block key
  // resolve a PPtr to (file, info); null + reason when it cannot be
  public static Tuple<SerializedFile, ObjectInfo> Resolve(SerializedFile sf, int fileID, long pid, out string why) {
    why = null;
    if (pid == 0) { why = "null"; return null; }
    var cab = CabOf(sf, fileID);
    if (cab == null) { why = "file id " + fileID + " past the externals"; return null; }
    string key;
    if (!Win.TryGetValue(cab, out key)) { why = "CAB " + cab + " in no block"; return null; }
    var d = Open(key);
    SerializedFile t;
    if (!d.TryGetValue(cab, out t)) { why = "CAB " + cab + " not in " + key; return null; }
    var oi = Info(t, pid);
    if (oi == null) { why = "PathID " + pid + " not in " + cab + "@" + key; return null; }
    return Tuple.Create(t, oi);
  }

  // ---------------------------------------------------------------- scan: CABs, Animators, Meshes of each block
  public static string Scan(string listFile, string outPrefix) {
    var keys = File.ReadAllLines(listFile).Where(l => l.Trim().Length > 0).ToArray();
    int n = 0, na = 0, nm = 0, nerr = 0;
    using (var wc = new StreamWriter(outPrefix + ".cabs.tsv"))
    using (var wa = new StreamWriter(outPrefix + ".anims.tsv"))
    using (var wm = new StreamWriter(outPrefix + ".meshes.tsv"))
    using (var wi = new StreamWriter(outPrefix + ".index.tsv"))
    using (var we = new StreamWriter(outPrefix + ".errors.tsv")) {
      foreach (var key in keys) {
        Dictionary<string, SerializedFile> d;
        try { d = Open(key); } catch (Exception e) { we.WriteLine(key + "\topen\t" + e.Message); nerr++; continue; }
        foreach (var kv in d) {
          var sf = kv.Value;
          wc.WriteLine(key + "\t" + kv.Key + "\t" + sf.m_Objects.Count + "\t" + sf.offset);
          foreach (var oi in sf.m_Objects) {
            try {
              if (oi.classID == 95) {
                var an = (Animator)Build(sf, oi.m_PathID);
                string gname = "?";
                if (an.m_GameObject.m_FileID == 0) { var g = Build(sf, an.m_GameObject.m_PathID) as GameObject; if (g != null) gname = g.m_Name; }
                var acab = an.m_Avatar.m_PathID == 0 ? "-" : (CabOf(sf, an.m_Avatar.m_FileID) ?? "?");
                wa.WriteLine(string.Join("\t", key, kv.Key, oi.m_PathID, gname, acab, an.m_Avatar.m_PathID, an.m_GameObject.m_PathID));
                na++;
              } else if (oi.classID == 6776977) {
                wi.WriteLine(string.Join("\t", key, kv.Key, oi.m_PathID, Name(sf, oi), oi.byteSize));
              } else if (oi.classID == 43) {
                wm.WriteLine(string.Join("\t", key, kv.Key, oi.m_PathID, Name(sf, oi), oi.byteSize));
                nm++;
              }
            } catch (Exception e) { we.WriteLine(key + "\t" + kv.Key + "#" + oi.m_PathID + "\t" + e.Message); nerr++; }
          }
        }
        CloseAll();
        if (++n % 200 == 0) Console.WriteLine("scanned " + n + "/" + keys.Length);
      }
    }
    return "blocks " + n + " animators " + na + " meshes " + nm + " errors " + nerr;
  }

  // objects of one class id in the listed blocks: block, CAB, pid, name, byte size
  public static string FindClass(string listFile, int classId, string outFile) {
    int n = 0;
    using (var w = new StreamWriter(outFile)) {
      foreach (var key in File.ReadAllLines(listFile).Where(l => l.Trim().Length > 0)) {
        Dictionary<string, SerializedFile> d;
        try { d = Open(key); } catch { continue; }
        foreach (var kv in d) foreach (var oi in kv.Value.m_Objects) if (oi.classID == classId) { w.WriteLine(string.Join("\t", key, kv.Key, oi.m_PathID, Name(kv.Value, oi), oi.byteSize, kv.Value.offset)); n++; }
        CloseAll();
      }
    }
    return "found " + n;
  }

  // the game's own bundle index (NapAssetBundleIndexAsset, class 6776977): blocks and bundles
  //   B <i> <blockHashName> <location>      K <i> <bundleHashName> <bundleHash> <blockIndex> <offset> <fileSize>
  //   A <asset path hash (AssetsManager.ContainerId of the asset path)> <bundle i>
  public static string NapIndex(string key, string cab, long pid, string outFile) {
    var sf = Open(key)[cab]; var oi = Info(sf, pid);
    var nap = new NapAssetBundleIndexAsset(Reader(sf, oi));
    using (var w = new StreamWriter(outFile)) {
      for (int i = 0; i < nap.m_BlockArray.Count; i++) { var b = nap.m_BlockArray[i]; w.WriteLine(string.Join("\t", "B", i, b.blockHashName, b.location)); }
      for (int i = 0; i < nap.m_BundleArray.Count; i++) { var b = nap.m_BundleArray[i]; w.WriteLine(string.Join("\t", "K", i, b.bundleHashName, b.bundleHash, b.blockIndex, b.offset, b.fileSize)); }
      foreach (var a in nap.m_AssetArray) w.WriteLine(string.Join("\t", "A", unchecked((ulong)a.pathHash), a.bundle));
    }
    return "blocks " + nap.m_BlockArray.Count + " bundles " + nap.m_BundleArray.Count + " assets " + nap.m_AssetArray.Count;
  }

  // asset path hash -> (block key, CAB) of the bundle the game index puts it in (zzz-prefab-index.py writes paths.tsv)
  public static Dictionary<string, Tuple<string, string>> Paths = new Dictionary<string, Tuple<string, string>>();
  public static void LoadPaths(string tsv) {
    Paths.Clear();
    foreach (var l in File.ReadLines(tsv)) { var q = l.Split('\t'); if (q.Length >= 3) Paths[q[0]] = Tuple.Create(q[1], q[2]); }
  }
  static Func<string, string> containerId;
  public static string ContainerId(string path) {
    if (containerId == null) containerId = (Func<string, string>)Delegate.CreateDelegate(typeof(Func<string, string>), typeof(AssetsManager).GetMethod("ContainerId", System.Reflection.BindingFlags.NonPublic | System.Reflection.BindingFlags.Static));
    return containerId(path);
  }
  static readonly Dictionary<SerializedFile, Dictionary<string, PPtr<AnimeStudio.Object>>> containers = new Dictionary<SerializedFile, Dictionary<string, PPtr<AnimeStudio.Object>>>();
  // an asset by its path, as the game loads it: path hash -> bundle (game index) -> the AssetBundle container entry
  public static Tuple<SerializedFile, ObjectInfo> ByPath(string assetPath, out string why) {
    why = null;
    var id = ContainerId(assetPath);
    Tuple<string, string> kc;
    if (!Paths.TryGetValue(id, out kc)) { why = "path not in the game index: " + assetPath; return null; }
    SerializedFile sf;
    if (!Open(kc.Item1).TryGetValue(kc.Item2, out sf)) { why = "CAB " + kc.Item2 + " not in " + kc.Item1; return null; }
    Dictionary<string, PPtr<AnimeStudio.Object>> c;
    if (!containers.TryGetValue(sf, out c)) {
      c = new Dictionary<string, PPtr<AnimeStudio.Object>>();
      foreach (var oi in sf.m_Objects) if (oi.classID == 142) foreach (var e in new AssetBundle(Reader(sf, oi)).m_Container) c[e.Key] = e.Value.asset;
      containers[sf] = c;
    }
    PPtr<AnimeStudio.Object> p;
    if (!c.TryGetValue(id, out p)) { why = "container of " + kc.Item2 + " lacks " + assetPath; return null; }
    return Resolve(sf, p.m_FileID, p.m_PathID, out why);
  }
  // the LOD mesh paths a NapLodController MonoBehaviour names (custom data after the MonoBehaviour fields: count, paths)
  public static List<string> LodPaths(SerializedFile sf, ObjectInfo oi) {
    var mb = new MonoBehaviour(Reader(sf, oi));
    var r = mb.reader; var l = new List<string>();
    int n = r.ReadInt32();
    if (n < 0 || n > 16) return l;
    for (int i = 0; i < n; i++) l.Add(r.ReadAlignedString());
    return l;
  }
  static readonly Dictionary<Tuple<SerializedFile, long>, string> scriptNames = new Dictionary<Tuple<SerializedFile, long>, string>();
  public static string ScriptOf(SerializedFile sf, ObjectInfo oi) {
    var mb = new MonoBehaviour(Reader(sf, oi));
    string why; var ms = Resolve(sf, mb.m_Script.m_FileID, mb.m_Script.m_PathID, out why);
    if (ms == null) return "?";
    var k = Tuple.Create(ms.Item1, ms.Item2.m_PathID); string s;
    if (!scriptNames.TryGetValue(k, out s)) { s = new MonoScript(Reader(ms.Item1, ms.Item2)).m_ClassName; scriptNames[k] = s; }
    return s;
  }

  public static void LoadWin(string tsv) {
    Win.Clear();
    foreach (var l in File.ReadLines(tsv)) { var q = l.Split('\t'); if (q.Length >= 2) Win[q[0]] = q[1]; }
  }

  static string Blk(string key) { return key.Substring(2); }
  static string Esc(string s) { return (s ?? "").Replace('\t', ' ').Replace('\n', ' '); }

  // ---------------------------------------------------------------- prefab walk
  // jobs: lines "<agent>\t<block key>\t<cab>\t<animator GameObject pathID>"
  // output lines:
  //   P <agent> <prefab name> <blk>
  //   R <agent> <go> <active> <static> <mesh name> <mesh blk> <mesh pid> <depth path>
  //   M <agent> <go> <slot> <mat name> <mat blk> <mat pid>
  //   T <agent> <tex pid> <tex name> <tex blk> <mat name> <prop>
  //   U <agent> <what> <reason>
  public static string Prefabs(string jobsFile, string outFile) {
    int nj = 0;
    using (var w = new StreamWriter(outFile)) {
      foreach (var line in File.ReadAllLines(jobsFile)) {
        var q = line.Split('\t'); if (q.Length < 4) continue;
        string agent = q[0], key = q[1], cab = q[2]; long gpid = long.Parse(q[3]);
        try {
          var d = Open(key); var sf = d[cab];
          var g = Build(sf, gpid) as GameObject;
          w.WriteLine(string.Join("\t", "P", agent, g.m_Name, Blk(key), cab));
          // the bundle's own assets: AssetBundle m_Container entries that point at this GameObject
          foreach (var oi in sf.m_Objects) {
            if (oi.classID != 142) continue;
            try {
              var ab = new AssetBundle(Reader(sf, oi));
              foreach (var c in ab.m_Container)
                if (c.Value.asset.m_FileID == 0 && c.Value.asset.m_PathID == gpid) w.WriteLine(string.Join("\t", "C", agent, Esc(c.Key)));
              w.WriteLine(string.Join("\t", "N", agent, ab.m_Container.Count));
            } catch (Exception e) { w.WriteLine(string.Join("\t", "U", agent, "assetbundle", Esc(e.Message))); }
          }
          var matSeen = new HashSet<string>(); var texSeen = new HashSet<string>();
          WalkGo(w, agent, sf, g, true, g.m_Name, matSeen, texSeen);
        } catch (Exception e) { w.WriteLine(string.Join("\t", "U", agent, "prefab", Esc(e.GetType().Name + ": " + e.Message))); }
        nj++;
        w.Flush();
      }
    }
    return "prefabs " + nj;
  }

  // GameObject m_IsActive: the byte after m_Name and the u16 m_Tag (Unity layout: components, layer, name, tag, active)
  public static int ActiveOf(SerializedFile sf, long pid) {
    var oi = Info(sf, pid); var r = Reader(sf, oi); r.Reset();
    int nc = r.ReadInt32();
    for (int i = 0; i < nc; i++) { r.ReadInt32(); r.ReadInt64(); }
    r.ReadInt32(); r.ReadAlignedString(); r.ReadUInt16();
    return r.ReadByte();
  }
  // Renderer m_Enabled: the byte right after the Component's m_GameObject PPtr
  public static int EnabledOf(SerializedFile sf, long pid) {
    var oi = Info(sf, pid); var r = Reader(sf, oi); r.Reset();
    r.ReadInt32(); r.ReadInt64();
    return r.ReadByte();
  }

  static void WalkGo(StreamWriter w, string agent, SerializedFile sf, GameObject g, bool parentActive, string path, HashSet<string> matSeen, HashSet<string> texSeen) {
    int act = ActiveOf(sf, g.m_PathID);
    bool active = parentActive && act == 1;
    Transform tr = null;
    SkinnedMeshRenderer smr = null; MeshRenderer mr = null; MeshFilter mf = null;
    SerializedFile smrF = null, mrF = null, mfF = null;
    List<string> lod = null;
    foreach (var cp in g.m_Components) {
      string why;
      var res = Resolve(sf, cp.m_FileID, cp.m_PathID, out why);
      if (res == null) { w.WriteLine(string.Join("\t", "U", agent, "component of " + Esc(path), why)); continue; }
      int cid = res.Item2.classID;
      if (cid == 4 || cid == 224) tr = Build(res.Item1, res.Item2.m_PathID) as Transform;
      else if (cid == 137) { smr = Build(res.Item1, res.Item2.m_PathID) as SkinnedMeshRenderer; smrF = res.Item1; }
      else if (cid == 23) { mr = Build(res.Item1, res.Item2.m_PathID) as MeshRenderer; mrF = res.Item1; }
      else if (cid == 33) { mf = Build(res.Item1, res.Item2.m_PathID) as MeshFilter; mfF = res.Item1; }
      else if (cid == 114 && lod == null && ScriptOf(res.Item1, res.Item2) == "NapLodController") lod = LodPaths(res.Item1, res.Item2);
    }
    if (smr != null) Renderer(w, agent, g.m_Name, active && EnabledOf(smrF, smr.m_PathID) == 1, false, smrF, smr.m_Mesh, smr.m_Materials, path, act, EnabledOf(smrF, smr.m_PathID), matSeen, texSeen, null, lod);
    if (mr != null) {
      var meshP = mf != null ? mf.m_Mesh : null;
      Renderer(w, agent, g.m_Name, active && EnabledOf(mrF, mr.m_PathID) == 1, true, meshP != null ? mfF : mrF, meshP, mr.m_Materials, path, act, EnabledOf(mrF, mr.m_PathID), matSeen, texSeen, mrF, lod);
    }
    if (tr == null) return;
    var trF = sf; // children PPtrs are in the transform's file, which is the GameObject's file in a prefab
    foreach (var ch in tr.m_Children) {
      string why;
      var res = Resolve(tr.assetsFile, ch.m_FileID, ch.m_PathID, out why);
      if (res == null) { w.WriteLine(string.Join("\t", "U", agent, "child of " + Esc(path), why)); continue; }
      var ct = Build(res.Item1, res.Item2.m_PathID) as Transform;
      if (ct == null) { w.WriteLine(string.Join("\t", "U", agent, "child of " + Esc(path), "not a transform")); continue; }
      var gres = Resolve(res.Item1, ct.m_GameObject.m_FileID, ct.m_GameObject.m_PathID, out why);
      if (gres == null) { w.WriteLine(string.Join("\t", "U", agent, "child go of " + Esc(path), why)); continue; }
      var cg = Build(gres.Item1, gres.Item2.m_PathID) as GameObject;
      WalkGo(w, agent, gres.Item1, cg, active, path + "/" + cg.m_Name, matSeen, texSeen);
    }
  }

  static void Renderer(StreamWriter w, string agent, string go, bool active, bool isStatic, SerializedFile meshSf, PPtr<Mesh> mesh, List<PPtr<Material>> mats, string path, int goAct, int enabled, HashSet<string> matSeen, HashSet<string> texSeen, SerializedFile matSf, List<string> lod) {
    if (matSf == null) matSf = meshSf;
    string src = "-", lodPath = lod != null && lod.Count > 0 ? lod[0] : "-";
    string mname = "-", mblk = "-", mpid = "-", mcab = "-";
    if (mesh == null) { mname = "(no MeshFilter)"; }
    else {
      string why; var res = Resolve(meshSf, mesh.m_FileID, mesh.m_PathID, out why);
      if (res == null) { if (why != "null") w.WriteLine(string.Join("\t", "U", agent, "mesh of " + go, why)); mname = why == "null" ? "(none)" : "?"; }
      else { mname = Name(res.Item1, res.Item2); mblk = Blk(KeyOf(res.Item1)); mpid = mesh.m_PathID.ToString(); mcab = res.Item1.fileName.ToLowerInvariant(); src = "pptr"; }
    }
    // m_Mesh left empty in the prefab: the game loads the NapLodController LOD0 mesh asset by path
    if (src == "-" && lodPath != "-") {
      string why; var res = ByPath(lodPath, out why);
      if (res == null) { w.WriteLine(string.Join("\t", "U", agent, "mesh of " + go, why)); mname = "?"; }
      else { mname = Name(res.Item1, res.Item2); mblk = Blk(KeyOf(res.Item1)); mpid = res.Item2.m_PathID.ToString(); mcab = res.Item1.fileName.ToLowerInvariant(); src = "path"; }
    }
    w.WriteLine(string.Join("\t", "R", agent, Esc(go), active ? 1 : 0, isStatic ? 1 : 0, Esc(mname), mblk, mpid, Esc(path), goAct, enabled, mcab, src, Esc(lodPath)));
    for (int i = 0; i < mats.Count; i++) {
      var mp = mats[i]; string why;
      var res = Resolve(matSf, mp.m_FileID, mp.m_PathID, out why);
      if (res == null) { w.WriteLine(string.Join("\t", "M", agent, Esc(go), i, "?", "-", mp.m_PathID)); if (why != "null") w.WriteLine(string.Join("\t", "U", agent, "material " + i + " of " + go, why)); continue; }
      var mat = Build(res.Item1, res.Item2.m_PathID) as Material;
      string mk = KeyOf(res.Item1) + "#" + mp.m_PathID;
      w.WriteLine(string.Join("\t", "M", agent, Esc(go), i, Esc(mat.m_Name), Blk(KeyOf(res.Item1)), mp.m_PathID, res.Item1.fileName.ToLowerInvariant()));
      if (!matSeen.Add(mk)) continue;
      foreach (var te in mat.m_SavedProperties.m_TexEnvs) {
        var tp = te.Value.m_Texture; if (tp == null || tp.m_PathID == 0) continue;
        string why2; var tr = Resolve(res.Item1, tp.m_FileID, tp.m_PathID, out why2);
        if (tr == null) { w.WriteLine(string.Join("\t", "U", agent, "texture " + te.Key + " of " + mat.m_Name, why2)); continue; }
        w.WriteLine(string.Join("\t", "T", agent, tp.m_PathID, Esc(Name(tr.Item1, tr.Item2)), Blk(KeyOf(tr.Item1)), Esc(mat.m_Name), Esc(te.Key), tr.Item2.classID, Blk(KeyOf(res.Item1)), mp.m_PathID, tr.Item1.fileName.ToLowerInvariant()));
      }
    }
  }

  // ---------------------------------------------------------------- mesh buffer hashes (replay/table.rs build loop)
  public static uint Crc(uint crc, byte[] d) {
    ulong c = ~crc; int i = 0, end = d.Length;
    for (; i + 8 <= end; i += 8) c = Sse42.X64.Crc32(c, BitConverter.ToUInt64(d, i));
    uint c32 = (uint)c;
    for (; i < end; i++) c32 = Sse42.Crc32(c32, d[i]);
    return ~c32;
  }
  public static string BufHash(byte[] data, uint width, uint usage, uint bind, uint cpu) {
    uint seed = data == null ? 0 : Crc(0, data);
    var desc = new byte[24];
    var u = new uint[] { width, usage, bind, cpu, 0, 0 };
    Buffer.BlockCopy(u, 0, desc, 0, 24);
    return Crc(seed, desc).ToString("x8");
  }
  static readonly int[] VSize = { 4, 2, 1, 1, 2, 2, 1, 1, 2, 2, 4, 4 };
  // port of table.rs parse_vertex_data: channels [14][4] and streams sid -> (stride, bytes)
  static bool ParseVD(byte[] raw, uint vcount, out byte[,] ch, out SortedDictionary<int, Tuple<int, byte[]>> streams) {
    ch = null; streams = null;
    int pos = 4;
    while (true) {
      int f = -1;
      for (int j = pos; j + 4 <= raw.Length; j++) if (raw[j] == 14 && raw[j + 1] == 0 && raw[j + 2] == 0 && raw[j + 3] == 0) { f = j; break; }
      if (f < 0) return false;
      int i = f - 4; pos = i + 5;
      if (i < 0 || i + 68 > raw.Length || BitConverter.ToUInt32(raw, i) != vcount || vcount == 0) continue;
      var c = new byte[14, 4];
      bool ok = true;
      for (int k = 0; k < 14; k++) { for (int b = 0; b < 4; b++) c[k, b] = raw[i + 8 + 4 * k + b]; if (c[k, 2] > 11 || c[k, 3] > 4) ok = false; }
      if (!ok || c[0, 3] != 3) continue;
      int size = (int)BitConverter.ToUInt32(raw, i + 8 + 56);
      Func<int, int> stride = s => { int m = 0; for (int k = 0; k < 14; k++) if (c[k, 0] == s && c[k, 3] > 0) m = Math.Max(m, c[k, 1] + VSize[c[k, 2]] * c[k, 3]); return m; };
      var sids = new SortedSet<int>(); for (int k = 0; k < 14; k++) if (c[k, 3] > 0) sids.Add(c[k, 0]);
      long tot = 0; foreach (var s in sids) tot = ((tot + 15) & ~15L) + (long)stride(s) * vcount;
      if (size == 0 || (long)i + 68 + size > raw.Length || !(tot <= size && size <= tot + 64)) continue;
      streams = new SortedDictionary<int, Tuple<int, byte[]>>();
      long off = 0;
      foreach (var s in sids) { int st = stride(s); off = (off + 15) & ~15L; int nb = st * (int)vcount; var b = new byte[nb]; Buffer.BlockCopy(raw, i + 68 + (int)off, b, 0, nb); streams[s] = Tuple.Create(st, b); off += nb; }
      ch = c; return true;
    }
  }
  static float Half(ushort h) { return (float)BitConverter.UInt16BitsToHalf(h); }

  // jobs: lines "<block key>\t<cab>\t<mesh pid>"; output: key cab pid name verts subs ib pos pos_dyn tex tex_dyn blend draw note
  public static string Hashes(string jobsFile, string outFile) {
    int n = 0;
    var jobs = File.ReadAllLines(jobsFile).Where(l => l.Trim().Length > 0).Select(l => l.Split('\t')).OrderBy(q => q[0]).ToList();
    using (var w = new StreamWriter(outFile)) {
      foreach (var q in jobs) {
        string key = q[0], cab = q[1]; long pid = long.Parse(q[2]);
        string name = "?";
        try {
          var sf = Open(key)[cab]; var oi = Info(sf, pid);
          name = Name(sf, oi);
          var raw = Raw(sf, oi);
          var m = new Mesh(Reader(sf, oi));
          uint vc = (uint)m.m_VertexCount;
          byte[,] ch; SortedDictionary<int, Tuple<int, byte[]>> st;
          if (!ParseVD(raw, vc, out ch, out st)) { w.WriteLine(string.Join("\t", key, cab, pid, Esc(name), vc, "-", "-", "-", "-", "-", "-", "-", "-", "vertex data not parsed")); continue; }
          var subs = m.m_SubMeshes.Select(s => Tuple.Create(s.firstByte, s.indexCount)).ToList();
          var idx = m.m_Indices;
          bool b32 = vc > 65535 || subs.Any(s => s.Item1 % 2 == 1) || (subs.Count > 1 && subs[1].Item1 == 4 * subs[0].Item2);
          byte[] ib;
          if (b32) { ib = new byte[idx.Count * 4]; for (int k = 0; k < idx.Count; k++) BitConverter.GetBytes(idx[k]).CopyTo(ib, 4 * k); }
          else { ib = new byte[idx.Count * 2]; for (int k = 0; k < idx.Count; k++) BitConverter.GetBytes((ushort)idx[k]).CopyTo(ib, 2 * k); }
          var ps = st.ContainsKey(ch[0, 0]) ? st[ch[0, 0]] : Tuple.Create(0, new byte[0]);
          string note = ps.Item1 != 40 ? "position stride " + ps.Item1 : "";
          int texSid = -1; for (int k = 3; k < 12; k++) if (ch[k, 3] > 0) { texSid = ch[k, 0]; break; }
          string th = "-", thd = "-";
          if (texSid >= 0) {
            var tb = st[texSid];
            th = BufHash(tb.Item2, (uint)tb.Item2.Length, 0, 1, 0);
            // blendshape meshes: every texcoord channel widened to float32
            if (m.m_Shapes != null && m.m_Shapes.shapes != null && m.m_Shapes.shapes.Count > 0) {
              var outb = new List<byte>(); bool okw = true;
              for (int v = 0; v < vc && okw; v++) {
                int ro = v * tb.Item1;
                for (int k = 3; k < 12 && okw; k++) {
                  if (ch[k, 3] == 0) continue;
                  int fmt = ch[k, 2], sz = VSize[fmt];
                  for (int e = 0; e < ch[k, 3]; e++) {
                    int o = ro + ch[k, 1] + e * sz; float x;
                    if (fmt == 0) x = BitConverter.ToSingle(tb.Item2, o);
                    else if (fmt == 1) x = Half(BitConverter.ToUInt16(tb.Item2, o));
                    else if (fmt == 2) x = tb.Item2[o] / 255f;
                    else if (fmt == 4) x = BitConverter.ToUInt16(tb.Item2, o) / 65535f;
                    else { okw = false; break; }
                    outb.AddRange(BitConverter.GetBytes(x));
                  }
                }
              }
              if (okw) { var ob = outb.ToArray(); thd = BufHash(ob, (uint)ob.Length, 0, 1, 0); }
            }
          }
          int bsid = ch[12, 3] > 0 ? ch[12, 0] : (ch[13, 3] > 0 ? ch[13, 0] : -1);
          string bh = bsid >= 0 ? BufHash(st[bsid].Item2, (uint)st[bsid].Item2.Length, 0, 1, 0) : "-";
          bool shapes = m.m_Shapes != null && m.m_Shapes.shapes != null && m.m_Shapes.shapes.Count > 0;
          w.WriteLine(string.Join("\t", key, cab, pid, Esc(name), vc, string.Join(",", subs.Select(s => s.Item1 + ":" + s.Item2)),
            BufHash(ib, (uint)ib.Length, 0, 2, 0),
            BufHash(ps.Item2, (uint)ps.Item2.Length, 0, 0x89, 0),
            shapes ? BufHash(null, (uint)ps.Item2.Length, 2, 1, 0x10000) : "-",
            th, thd, bh, BufHash(null, vc * 40, 0, 0x19, 0), note));
        } catch (Exception e) { w.WriteLine(string.Join("\t", key, cab, pid, Esc(name), "-", "-", "-", "-", "-", "-", "-", "-", "-", Esc("error " + e.Message))); }
        if (++n % 200 == 0) { Console.WriteLine("hashed " + n + "/" + jobs.Count); w.Flush(); }
      }
    }
    return "hashed " + n;
  }
}
