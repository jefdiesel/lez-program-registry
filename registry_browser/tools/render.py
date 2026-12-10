#!/usr/bin/env python3
"""Renders qml/Main.qml to PNG files without Basecamp, answering its module calls from a file
of program_registry replies (recorded with tools/record.py over logosctl, or built from the real
registry's entries with tools/answers_from_list.py), the way the Names app's tools/replay.py does.
Every render also runs a width probe: each visible item whose drawn right edge (window
coordinates, after any clipping parent) passes the window's width by more than 1 px is printed
as an OVERRUN, and one a clipping parent (a pane's scroll area, the list) cuts off at the right
as CUT; either fails the run. Text that elides, and a field that clips its own text, is not a
problem: it draws within its width.

  render.py <qml binary> <Logos.Theme import dir> <answers.json> <out dir> [--widths 1280,700,390] [scenario ...]

<Logos.Theme import dir> is the `src/qml` folder of a logos-design-system checkout (the real
tokens). Set QT_QPA_PLATFORM=offscreen to run without a display. A call with no recorded
answer gets no reply, as a module that never answers would: the screen must still draw.
Files are named <scenario>-<width>.png.

Scenarios: list (the list as it opens), detail (the newest entry opened: an app listed in trust
for its developer), program-detail (a deployer entry), search (a name search: reads every page),
filter-verified (the Verified pill), filter-mine (the Mine pill), freeze-confirm (an author
change's confirm sheet), nomodule (no program_registry at all), add (the + Add form with a name
check, a plan and its stub), add-noname (Name it unticked: the plan signs no LNS name), add-sheet
(its approval card), add-error (Preview without an account: the notice by the button),
add-guess (Guess from repository and its hint), add-name-free (a name not yet registered).
"""
import json, os, re, subprocess, sys, tempfile

HERE = os.path.dirname(os.path.abspath(__file__))

BRIDGE = r"""
    width: %(width)s; height: %(height)s
    property var recorded: %(answers)s
    property bool absent: %(absent)s
    property var atShot: null          // a scenario's last step, run just before the picture
    property var logos: QtObject {
        function callModuleAsync(module, method, args, callback, timeout) {
            if (root.absent) { Qt.callLater(function() { callback("") }); return }
            var key = method + " " + JSON.stringify(args)
            var reply = root.recorded[key] !== undefined ? root.recorded[key] : root.recorded[method]
            if (reply === undefined) { console.log("unrecorded call: " + key); return }
            Qt.callLater(function() { callback(reply) })
        }
    }
    function byModule(name) { var a = root.items.filter(function(u) { return u.module === name }); return a.length ? a[0] : null }
    /// The width probe: what is drawn past the window's right edge.
    function probe(it, clipRight, out) {
        if (!it || !it.visible || it.opacity === 0) return
        var p = it.mapToItem(root, 0, 0)
        var right = p.x + it.width
        // A Text or input that doesn't elide or clip draws its whole line, whatever its width.
        if (!it.clip && it.paintedWidth !== undefined && (it.elide === undefined || it.elide === Text.ElideNone)) right = Math.max(right, p.x + it.paintedWidth)
        var drawn = Math.min(right, clipRight)
        var what = (it.width > 0 || it.paintedWidth > 0) && drawn > root.width + 1 ? "OVERRUN " : (it.width > 0 || it.paintedWidth > 0) && right > clipRight + 1 ? "CUT " : ""
        if (what)
            out.push(what + String(it).split("(")[0] + (it.text !== undefined ? " \"" + String(it.text).slice(0, 50).replace(/\n/g, " ") + "\"" : "")
                     + " x=" + Math.round(p.x) + " w=" + Math.round(it.width) + (it.paintedWidth !== undefined ? " painted=" + Math.round(it.paintedWidth) : "") + " right=" + Math.round(drawn))
        var nextClip = it.clip ? Math.min(clipRight, p.x + it.width) : clipRight
        for (var i = 0; i < it.children.length; i++) probe(it.children[i], nextClip, out)
    }
    Timer {
        interval: 1500; running: true
        onTriggered: {
            %(scenario)s
            shot.start()
        }
    }
    Timer {
        id: shot; interval: 1500
        onTriggered: {
            if (root.atShot) root.atShot()
            var out = []
            root.probe(root, 1e9, out)
            for (var i = 0; i < out.length; i++) console.log(out[i])
            console.log("PROBED width " + root.width)
            root.grabToImage(function(r) { r.saveToFile("%(out)s"); Qt.quit() })
        }
    }
"""

ADD = ('root.startAdd(); root.addRepo = "https://github.com/jefdiesel/vest"; root.addModule = "vesting_ui"; root.myAccount = "%(account)s"; ')
SCENARIOS = {
    "list": "",
    "detail": "if (root.items.length) root.open(root.items[0])",
    "program-detail": 'var d = root.byModule("vest-token") || root.items.filter(function(u) { return u.hasProgram })[0]; if (d) root.open(d)',
    "search": 'root.searchFor("%(search)s")',
    "filter-verified": 'root.setFilter("verified")',
    "filter-mine": 'root.myAccount = "%(account)s"; root.setFilter("mine")',
    "freeze-confirm": 'var d = root.byModule("vest-token"); if (d) { root.open(d); var c = JSON.parse(root.recorded["plan_add"]).value.change; '
                      'c.what = "Freeze"; c.summary.irreversible = true; c.summary.current = { name: "vest-token", version: "0.4.1", kind: "deployer", revision: 1, author: d.author }; root.change = c; '
                      'root.atShot = function() { detailFlick.contentY = Math.max(0, detailFlick.contentHeight - detailFlick.height) } }',
    "nomodule": "",
    "add": ADD + 'root.addName = "vesting"; root.nameCheck = { name: "vesting", value: JSON.parse(root.recorded["check_claim"]).value }; '
                 'root.plan = JSON.parse(root.recorded["plan_add"]).value; root.stubOpen = true; root.scrollAddToEnd()',
    "add-noname": ADD + 'root.addUseName = false; root.plan = JSON.parse(root.recorded["__plan_noname"]).value; root.scrollAddToEnd()',
    "add-sheet": ADD + 'root.addUseName = false; root.plan = JSON.parse(root.recorded["__plan_noname"]).value; root.remoteOk = true; root.reviewPlan()',
    "add-error": 'root.startAdd(); root.addRepo = "https://github.com/jefdiesel/vest"; root.addModule = "vesting_ui"; root.addUseName = false; root.remoteOk = true; root.previewPressed(); root.scrollAddToEnd()',
    "add-guess": 'root.startAdd(); root.addRepo = "https://github.com/jefdiesel/vest"; root.guessModule()',
    "add-name-free": ADD + 'root.addName = "vestdemo"; '
                     'root.nameCheck = { name: "vestdemo", value: { leg1_lns: { status: "failed", check: "lns_not_registered" }, failed_check: "lns_not_registered" } }',
}


def main():
    args = sys.argv[1:]
    widths = [1280, 700, 390]
    if "--widths" in args:
        i = args.index("--widths")
        widths = [int(w) for w in args[i + 1].split(",")]
        del args[i:i + 2]
    qml, theme_dir, answers_path, out_dir = args[:4]
    wanted = args[4:] or list(SCENARIOS)
    answers = json.load(open(answers_path))
    search = answers.pop("__search", "")
    account = answers.pop("__account", "")
    source = open(os.path.join(HERE, "..", "qml", "Main.qml")).read()
    marker = "Item {\n    id: root\n"
    assert marker in source, "Main.qml no longer starts the way the harness expects"
    os.makedirs(out_dir, exist_ok=True)
    # The theme first, then whatever the Qt install needs (a bare `qml` from nixpkgs needs its
    # own lib/qt-6/qml listed). Logos.Theme keeps a settings file under HOME: point HOME at a
    # scratch folder when rendering.
    imports = os.pathsep.join(p for p in [theme_dir, os.environ.get("QML_IMPORT_PATH", "")] if p)
    env = dict(os.environ, QML_IMPORT_PATH=imports, QT_QPA_PLATFORM=os.environ.get("QT_QPA_PLATFORM", "offscreen"))
    failed = 0
    overruns = 0
    for scenario in wanted:
        for width in widths:
            out = os.path.abspath(os.path.join(out_dir, f"{scenario}-{width}.png"))
            if os.path.exists(out):
                os.unlink(out)
            bridge = BRIDGE % {"answers": json.dumps(answers), "absent": "true" if scenario == "nomodule" else "false", "width": width, "height": 900,
                               "scenario": SCENARIOS[scenario] % {"search": search, "account": account}, "out": out}
            # Beside Main.qml, so its relative imports (logic.mjs, RegistryLabel.qml) resolve.
            with tempfile.NamedTemporaryFile("w", suffix=".qml", delete=False, dir=os.path.join(HERE, "..", "qml")) as handle:
                handle.write(source.replace(marker, marker + bridge, 1))
            probed = False
            over = []
            try:
                result = subprocess.run([qml, handle.name], capture_output=True, text=True, timeout=60, env=env)
                lines = [re.sub(r"^qml: ", "", l) for l in result.stderr.splitlines()]
                over = [l for l in lines if l.startswith(("OVERRUN ", "CUT "))]
                probed = any(l.startswith("PROBED width") for l in lines)
                problems = [l for l in lines if l.strip() and not l.startswith(("OVERRUN ", "CUT ", "PROBED ")) and "qt.qpa.fonts" not in l
                            and "propagateSizeHints" not in l and "unrecorded call" not in l]
            except subprocess.TimeoutExpired:
                problems = ["did not quit within 60 s"]
            finally:
                os.unlink(handle.name)  # never leave it beside Main.qml: the package build copies qml/ whole
            ok = os.path.exists(out) and probed
            failed += not ok
            overruns += len(over)
            print(f"{scenario} @{width}: {'ok' if ok else 'FAILED'}, {len(over)} overrun{'' if len(over) == 1 else 's'} or cut",
                  *(over[:12] + problems[:8]), sep="\n  " if (over or problems) else " ")
    print(f"total: {failed} failed render{'' if failed == 1 else 's'}, {overruns} overrun{'' if overruns == 1 else 's'}")
    sys.exit(1 if failed or overruns else 0)


main()
