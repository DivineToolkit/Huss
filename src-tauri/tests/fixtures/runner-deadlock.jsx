// Written by Huss: opens the Deadlock template (unless it is already open), loads this skin into it
// (intro, gameplay recording, theme colour, names) and saves it as the skin's own project.
// To run it again by hand: File > Scripts > Run Script File.
(function () {
    var dir = new Folder("D:/Only Edit/Tëmplates/Deadlock Template/Footages/Haze Ниндзя");
    var log = new File(dir.fsName + "/SkinShot/SkinShot log.txt");
    if (log.exists) return;   // already running or done (the app may knock more than once while After Effects starts)
    log.encoding = "UTF-8"; if (log.open("w")) { log.write("working\n"); log.close(); }
    function done(ok, msg) {
        var f = new File(dir.fsName + "/SkinShot/SkinShot log.txt");
        f.encoding = "UTF-8";
        if (f.open("w")) { f.write((ok ? "ok" : "error") + "\n" + msg); f.close(); }
        if (!ok) alert("Huss\n\n" + msg);
    }
    try {
        var project = new File("D:/Only Edit/Tëmplates/Deadlock Template/Deadlock Source.aep");
        var open = app.project && app.project.file && app.project.file.fsName.toLowerCase() === project.fsName.toLowerCase();
        if (!open) {
            if (!project.exists) { done(false, "The Deadlock project was not found:\n" + project.fsName); return; }
            var foot = "d:/only edit/tëmplates/deadlock template/footages";
            var cur = app.project && app.project.file;
            if (cur && cur.fsName.replace(/\\/g, "/").toLowerCase().indexOf(foot + "/") === 0) app.project.save();
            app.open(project);
        }
        $.evalFile(new File("C:/Program Files/Huss/ae/Deadlock Loader.jsx"));
        var r = $.global.SkinShotDeadlock.load(dir);
        done(r.ok, r.message);
    } catch (e) { done(false, (e.message || String(e)) + (e.line ? " (line " + e.line + ")" : "")); }
})();
