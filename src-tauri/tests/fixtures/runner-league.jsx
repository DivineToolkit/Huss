// Written by Huss: opens the Spotlight template (unless it is already open), loads this skin into it
// through the Ability Bar (videos, names, colours, icons) and saves it as the skin's own project.
// To run it again by hand: File > Scripts > Run Script File, or "Load from SkinShot" in the Ability Bar panel.
(function () {
    var dir = new Folder("D:/Only Edit/Tëmplates/Spotlight Template/Footages/Jinx's Star Guardian");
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
        var project = new File("D:/Only Edit/Tëmplates/Spotlight Template/Spotlight Template.aep");
        var open = app.project && app.project.file && app.project.file.fsName.toLowerCase() === project.fsName.toLowerCase();
        if (!open) {
            if (!project.exists) { done(false, "The Spotlight project was not found:\n" + project.fsName); return; }
            // another skin's own project is saved first, so opening the template asks nothing and loses nothing
            var foot = "d:/only edit/tëmplates/spotlight template/footages";
            var cur = app.project && app.project.file;
            if (cur && cur.fsName.replace(/\\/g, "/").toLowerCase().indexOf(foot + "/") === 0) app.project.save();
            app.open(project);
        }
        $.global.ABILITYBAR_HEADLESS = true;
        try { $.evalFile(new File("D:/Only Edit/Tëmplates/Tools/Ability Bar/Ability Bar.jsx")); } finally { $.global.ABILITYBAR_HEADLESS = false; }
        var r = $.global.AbilityBar.loadSkinShot(dir);
        done(r.ok, r.message);
    } catch (e) { done(false, (e.message || String(e)) + (e.line ? " (line " + e.line + ")" : "")); }
})();
