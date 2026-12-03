// Registry for Basecamp: one list of the LEZ Program Registry, where an entry is an app, a
// program, or both (there is no Apps/Programs split). Filter it (All, Verified, Has program,
// Installable, Mine), open an entry to see its three-check verdict (LNS name record, repository
// metadata.json, release files) and which check failed, or its program's code status and IDL;
// add an app or program from one screen (+ Add); and, for an entry your lezreg wallet
// authors, update or freeze it.
//
// A front end on the `program_registry` core module, which reads the sequencer itself; nothing
// here talks to the network. Changes are prepared by the module (`prepare_*`, `plan_add`), shown
// on a confirm sheet, and signed by your own `lezreg` CLI wallet (`submit`, `confirm_add`). LNS
// names are registered in the Names Wallet (its module signs only for that app): this app checks
// a name and hands off to it.
//
// Controls are drawn here, as the Names app does, so it looks the same whatever style the host
// applies; colours come from the shared Logos theme.

import QtQuick
import QtQuick.Layouts
import Logos.Theme
import "logic.mjs" as Logic

Item {
    id: root

    // ── State ───────────────────────────────────────────────────────────
    property var config: null          // config_get: {sequencer, registry, storage_api, …}
    property var items: []             // listed rows, each Logic.unified(item): apps and programs in one list
    property string next: ""           // the list's cursor for the next page
    property int total: 0
    property string query: ""          // the search shown, "" for the full list
    property string filter: "all"      // the filter pill: all, verified, has_program, installable, mine
    property string myAccount: ""      // the account the person's lezreg wallet signs with (Mine, + Add)
    // false once the module turned out to be older than list_unified: then the plain list
    // (list_entries / search_name) is shown, as before.
    property bool unifiedOk: true
    readonly property var shown: items.filter(function(u) { return root.unifiedOk ? Logic.matchesQuery(u, root.query) : true })
    property bool loading: false
    property string problem: ""        // why the list could not be read
    property var selected: null        // the listed row open on the right
    property var claim: null           // check_app for it: the live three-check verdict (module-fetched)
    property bool claimBusy: false
    property string claimLgx: ""       // a downloaded .lgx to check its release files against
    // The + Add form (right pane): one screen, one approval.
    property bool adding: false
    property string addRepo: ""
    property string addModule: ""
    property string addProgram: ""
    property bool addDeployer: false
    property string addLgx: ""
    property bool addUseName: true
    property string addName: ""
    property var nameCheck: null       // check_claim for the project's LNS name
    property bool nameBusy: false
    property var plan: null            // plan_add's answer
    property bool planBusy: false
    property bool stubOpen: false
    property bool addSheet: false      // the confirm sheet is for the plan (confirm_add), not an author change
    property var resolved: null        // resolve_program for its program
    property var idl: null             // get_idl
    property var label: null           // program_label (the local verify mark)
    property var community: []         // third_party_entries
    property bool settingsOpen: false
    property string editVersion: ""
    property string editDescription: ""
    property var change: null          // a prepared change on the confirm sheet
    property var job: null             // the last submitted change
    property string uploadedLine: ""   // what the last add put on Logos Storage before signing
    property var requests: []          // changes other apps submitted, waiting for approval
    property bool remoteOk: false      // the person ticked "this spends real funds on <sequencer>"
    // Sign / Approve buttons rest for a moment after a card appears or changes, so a click meant
    // for something else can't land on them as the layout shifts.
    property bool armed: false
    readonly property bool remote: !!(config && config.sequencer && config.sequencer.indexOf("https://") === 0)
    onChangeChanged: { armed = false; armTimer.restart() }
    onRequestsChanged: { armed = false; armTimer.restart() }
    Timer { id: armTimer; interval: 1500; onTriggered: root.armed = true }
    property string notice: ""

    readonly property bool bridgeReady: typeof logos !== "undefined" && !!logos && !!logos.callModuleAsync

    // ── Look (the Names app's tokens) ───────────────────────────────────
    readonly property color slate: Theme.palette.background
    readonly property color card: Theme.isDark ? Theme.palette.backgroundSecondary : Theme.palette.surfaceRaised
    readonly property color raised: Theme.isDark ? Theme.palette.surface : Theme.palette.backgroundButton
    readonly property color line: Theme.palette.border
    readonly property color ink: Theme.palette.text
    readonly property color dim: Theme.palette.textSecondary
    readonly property color faint: Theme.palette.textPlaceholder
    readonly property color brass: Theme.isDark ? Theme.palette.warning : Theme.palette.primary
    readonly property color alarm: Theme.palette.error
    readonly property color good: Theme.palette.success
    function px(size) { return Math.round(size * (Theme.typography.scale || 1)) }
    readonly property string sans: "Avenir Next"
    readonly property string mono: "Menlo"

    // ── The module ──────────────────────────────────────────────────────
    /// Asks program_registry; exactly one of done(value) and failed(message, code) runs, later.
    function ask(method, args, done, failed, patience) {
        if (!bridgeReady) {
            Qt.callLater(function() { failed("This screen needs to run inside Basecamp.", "no_bridge") })
            return
        }
        logos.callModuleAsync("program_registry", method, args, function(reply) {
            var a = Logic.answer(reply)
            if (a.ok) done(a.value)
            else failed(a.error, a.code)
        }, patience || 20000)
    }

    function loadConfig() {
        ask("config_get", [], function(v) {
            config = v
            if (v.registry) loadList(false)
            else { settingsOpen = true; problem = "No registry is set: see Settings." }
        }, function(e) { problem = e })
    }


    /// The list: list_unified (apps and programs, deduplicated, with verdicts), filtered by the
    /// pill; the search box narrows what is loaded. With an older module, the plain list.
    function loadList(more) {
        loading = true
        problem = ""
        if (!unifiedOk) { loadLegacy(more); return }
        var o = Logic.listOptions(filter, more ? next : "", myAccount)
        if (!o.ok) { loading = false; problem = o.error; if (!more) { items = []; next = ""; total = 0 } return }
        ask("list_unified", [JSON.stringify(o.options)], function(v) {
            var got = (v.items || []).map(function(i) { return Logic.unified(i) })
            items = more ? items.concat(got) : got
            next = v.next || ""
            total = v.total || 0
            loading = false
        }, function(e, code) {
            // An older program_registry has no list_unified: show the plain list, as before. A
            // timeout is not that (the list reads LNS names and descriptors and can be slow): it is
            // shown as a problem, and Retry asks again.
            if (code === "no_module" || /unknown method|no such method|method .*not found|not a method/i.test(e)) {
                unifiedOk = false
                notice = "This program_registry module is older than the one list of apps and programs: showing the plain list. Update it from the catalog for apps and their checks."
                loadLegacy(more)
                return
            }
            problem = e; loading = false
        }, 60000)
    }

    function loadLegacy(more) {
        if (query !== "") {
            ask("search_name", [query, 50], function(v) {
                items = v.items.map(function(i) { return Logic.unified(i) }); next = ""; total = v.items.length; loading = false
                if (v.truncated) notice = "The search looked at the newest " + v.scanned + " entries."
            }, function(e) { problem = e; loading = false })
            return
        }
        ask("list_entries", [more ? next : "", 25], function(v) {
            var got = v.items.map(function(i) { return Logic.unified(i) })
            items = more ? items.concat(got) : got
            next = v.next || ""
            total = v.total
            loading = false
        }, function(e) { problem = e; loading = false })
    }

    function setFilter(key) {
        filter = key
        selected = null
        loadList(false)
    }

    function open(u) {
        adding = false
        addSheet = false
        selected = u
        resolved = null; idl = null; label = null; community = []
        claim = null; claimBusy = false; claimLgx = ""
        change = null
        editVersion = u.entry ? u.entry.version : ""
        editDescription = u.entry ? u.entry.description : ""
        if (u.hasProgram && u.program) {
            ask("resolve_program", [u.program], function(v) { resolved = v }, function(e) { notice = e })
            ask("program_label", [u.program], function(v) { label = v }, function(e) {})
            ask("third_party_entries", [u.program], function(v) { community = v }, function(e) {})
            ask("get_idl", [u.program], function(v) { idl = v }, function(e) { idl = { status: "unavailable: " + e, idl: null } }, 30000)
        }
        // An app's verdict, checked again now against its LNS name (the list's may be older).
        if (u.lnsName) checkNow()
    }

    /// The three checks for the open entry, by the module (check_app): the LNS name, then the
    /// repository's metadata.json and its release digests, read from GitHub; the release files
    /// themselves when the person gives the downloaded .lgx. The row in the list gets the verdict.
    function checkNow(refresh) {
        var u = selected
        if (!u) return
        var input = Logic.checkInput(u, claimLgx)
        if (refresh) input.refresh = true
        claimBusy = true
        ask("check_app", [JSON.stringify(input)], function(v) {
            if (root.selected !== u) return
            claim = v; claimBusy = false
            var i = items.indexOf(u)
            if (i >= 0) {
                var next = items.slice()
                next[i] = Logic.withVerdict(u, v)
                items = next
                selected = next[i]
            }
        }, function(e, code) {
            if (root.selected === u) { claimBusy = false; notice = "The check could not run: " + e + (code ? " (" + code + ")" : "") }
        }, 60000)
    }

    // ── + Add ───────────────────────────────────────────────────────────
    readonly property var addForm: ({ repo: addRepo, module: addModule, publisher: myAccount, program: addProgram, deployer: addDeployer,
                                      lgxPath: addLgx, useName: addUseName, lnsName: addName, allowRemote: remote && remoteOk })

    function startAdd() {
        addFollow = false
        selected = null
        change = null
        addSheet = false
        plan = null
        nameCheck = null
        stubOpen = false
        adding = true
    }

    function checkName() {
        var name = Logic.lnsNameText(addName)
        if (!name) { notice = "Type the project's LNS name first."; return }
        if (!Logic.isModuleName(addModule.trim())) { notice = "Type the module name first: the name check looks for that module's record."; return }
        nameBusy = true
        nameCheck = null
        var input = { module: addModule.trim(), lns_name: name }
        var r = Logic.parseRepoUrl(addRepo)
        if (r.ok) input.repo = r.url
        ask("check_claim", [JSON.stringify(input)], function(v) { nameCheck = { name: name, value: v }; nameBusy = false },
            function(e, code) { nameBusy = false; notice = "The name could not be checked: " + e + (code ? " (" + code + ")" : "") }, 60000)
    }

    readonly property var nameState: nameCheck && nameCheck.name === Logic.lnsNameText(addName) ? Logic.nameStatus(nameCheck.value, nameCheck.name, addModule.trim()) : null

    function preparePlan() {
        notice = ""
        plan = null
        change = null
        addSheet = false
        var why = Logic.addProblem(addForm)
        if (why) { notice = why; return }
        if (addUseName && !(nameState && nameState.usable)) {
            notice = "Check the LNS name first (it must be registered, and yours), or untick “Name it”."
            return
        }
        if (remote && !remoteOk) {
            notice = "This sequencer (" + config.sequencer + ") is not on this machine: an entry there spends real funds. Tick the box first."
            return
        }
        planBusy = true
        ask("plan_add", [JSON.stringify(Logic.addInput(addForm))], function(v) { plan = v; planBusy = false; Qt.callLater(scrollAddToEnd) },
            function(e, code) { planBusy = false; notice = e + (code ? " (" + code + ")" : "") }, 60000)
    }

    function reviewPlan() {
        if (!plan || !plan.change) return
        addSheet = true
        change = plan.change
        Qt.callLater(scrollAddToEnd)
    }

    /// Brings what just appeared at the end of the + Add form (the plan, the confirm sheet) into
    /// view, also as the layout grows to fit it; a flick by the person stops it.
    property bool addFollow: false
    function scrollAddToEnd() {
        addFollow = true
        addFlick.contentY = Math.max(0, addFlick.contentHeight - addFlick.height)
    }

    function confirmPlan() {
        var p = plan
        change = null
        addSheet = false
        plan = null
        remoteOk = false   // asked again for every change
        uploadedLine = ""
        notice = "Putting the app descriptor and stub site on Logos Storage, then signing…"
        // The uploads (Basecamp's Storage module) come first: a longer wait than a plain submit.
        ask("confirm_add", [JSON.stringify(p)], function(v) {
            notice = ""
            uploadedLine = Logic.uploadedText(v.uploaded, p.stub_preview ? p.stub_preview.lns_name : "")
            job = v; pollJob()
        }, function(e, code) {
            notice = e + (code ? " (" + code + ")" : "")
            // Storage could not take the files: nothing was signed and the module keeps the plan,
            // so it can be reviewed and confirmed again once Storage runs.
            if (code === "storage_failed") plan = p
        }, 120000)
    }

    // The Names Wallet registers names: its module signs only for that app, so the name is
    // handed over (copied) and the app opened.
    function copyText(text) {
        clipboard.text = text
        clipboard.selectAll()
        clipboard.copy()
        notice = "Copied: " + Logic.clean(text)
    }
    function openNamesWallet() {
        if (bridgeReady && logos.request) logos.request("basecamp.apps.launch", { app: "names_ui" }, function() {})
        else notice = "Open the Names Wallet from Basecamp's apps, register the name there, then press Check name again."
    }
    TextEdit { id: clipboard; visible: false }

    function prepare(method, fields) {
        notice = ""
        var input = Object.assign({ entry: selected.address }, fields)
        // A sequencer that is not on this machine spends real funds: only when the person said so.
        if (remote) {
            if (!remoteOk) {
                notice = "This sequencer (" + config.sequencer + ") is not on this machine: changes there spend real funds. Tick the box first."
                return
            }
            input.allow_remote = true
        }
        ask(method, [JSON.stringify(input)], function(v) { change = v }, function(e, code) { notice = e + (code ? " (" + code + ")" : "") })
    }

    function submitChange() {
        var c = change
        change = null
        remoteOk = false   // "spends real funds" is asked again for every change
        ask("submit", [JSON.stringify(c)], function(v) { job = v; pollJob() }, function(e, code) { notice = e + (code ? " (" + code + ")" : "") })
    }

    function pollJob() {
        if (!job || job.state !== "running") return
        ask("submit_status", [job.job], function(v) {
            job = v
            if (v.state === "running") jobTimer.start()
            else if (v.state === "applied") { if (selected && !adding) open(selected); else loadList(false) }
        }, function(e) { notice = e })
    }

    Timer { id: jobTimer; interval: 2000; onTriggered: root.pollJob() }

    // Other apps can't sign through the registry: their changes wait here for the person.
    function loadRequests() {
        ask("pending_requests", [], function(v) {
            // Oldest first; and only a real change re-arms the buttons (a poll that returns the same
            // list must not disable Approve under the cursor).
            var sorted = (v || []).slice().sort(function(a, b) { return a.at - b.at })
            if (JSON.stringify(sorted) !== JSON.stringify(requests)) requests = sorted
        }, function(e) {})
    }
    function answerRequest(id, approve) {
        ask(approve ? "approve_request" : "deny_request", [id], function(v) {
            if (approve) { job = v; pollJob() }
            loadRequests()
        }, function(e, code) { notice = e + (code ? " (" + code + ")" : ""); loadRequests() })
    }
    Timer { interval: 5000; running: root.bridgeReady; repeat: true; triggeredOnStart: true; onTriggered: root.loadRequests() }

    Component.onCompleted: loadConfig()

    // ── Controls ────────────────────────────────────────────────────────
    component Action: Rectangle {
        id: action
        property string label: ""
        property bool strong: false
        property bool grave: false
        property bool enabledNow: true
        readonly property color fill: grave ? root.alarm : root.brass
        signal pressed()
        implicitWidth: actionText.implicitWidth + 24
        implicitHeight: 34
        radius: 6
        color: !enabledNow ? "transparent" : strong ? (area.containsMouse ? Qt.lighter(fill, 1.08) : fill) : (area.containsMouse ? root.raised : "transparent")
        border.width: strong && enabledNow ? 0 : 1
        border.color: grave ? root.alarm : root.line
        opacity: enabledNow ? 1 : 0.55
        Text { textFormat: Text.PlainText;
            id: actionText
            anchors.centerIn: parent
            text: action.label
            color: action.strong && action.enabledNow ? root.slate : action.grave ? root.alarm : root.ink
            font.family: root.sans
            font.pixelSize: root.px(15)
            font.weight: Font.DemiBold
        }
        MouseArea {
            id: area
            anchors.fill: parent
            hoverEnabled: true
            enabled: action.enabledNow
            cursorShape: Qt.PointingHandCursor
            onClicked: action.pressed()
        }
    }

    component Field: Rectangle {
        id: field
        property alias text: input.text
        property string placeholder: ""
        property bool monospace: false
        signal accepted()
        implicitHeight: 34
        radius: 6
        color: root.slate
        border.width: 1
        border.color: input.activeFocus ? root.brass : root.line
        TextInput {
            id: input
            anchors.fill: parent
            anchors.leftMargin: 10
            anchors.rightMargin: 10
            verticalAlignment: TextInput.AlignVCenter
            color: root.ink
            clip: true
            font.family: field.monospace ? root.mono : root.sans
            font.pixelSize: root.px(14)
            selectByMouse: true
            onAccepted: field.accepted()
        }
        Text { textFormat: Text.PlainText;
            anchors.fill: input
            anchors.leftMargin: 10
            verticalAlignment: Text.AlignVCenter
            visible: input.text === "" && !input.activeFocus
            text: field.placeholder
            color: root.faint
            font.family: root.sans
            font.pixelSize: root.px(14)
        }
    }

    /// Deployer (proven) or Community (unproven).
    component KindBadge: Rectangle {
        property string kind: "deployer"
        readonly property var badge: Logic.kindBadge(kind)
        implicitWidth: badgeText.implicitWidth + 14
        implicitHeight: 22
        radius: 11
        color: badge.proven ? Qt.rgba(root.good.r, root.good.g, root.good.b, 0.16) : Qt.rgba(root.brass.r, root.brass.g, root.brass.b, 0.16)
        Text { textFormat: Text.PlainText;
            id: badgeText
            anchors.centerIn: parent
            text: parent.badge.text
            color: parent.badge.proven ? root.good : root.brass
            font.family: root.sans
            font.pixelSize: root.px(12)
            font.weight: Font.DemiBold
        }
    }

    component Row2: RowLayout {
        property string key: ""
        property string value: ""
        property bool monospace: false
        property color tone: root.ink
        Layout.fillWidth: true
        spacing: 12
        Text { textFormat: Text.PlainText; text: parent.key; color: root.dim; font.family: root.sans; font.pixelSize: root.px(13); Layout.preferredWidth: 120; Layout.alignment: Qt.AlignTop }
        Text { textFormat: Text.PlainText; text: Logic.clean(parent.value); color: parent.tone; font.family: parent.monospace ? root.mono : root.sans; font.pixelSize: root.px(13); wrapMode: Text.WrapAnywhere; Layout.fillWidth: true }
    }

    function toneColor(tone) { return tone === "good" ? root.good : tone === "warn" ? root.brass : tone === "bad" ? root.alarm : root.dim }

    /// A small state mark: words and a tone (shape and words, not colour alone).
    component Pill: Rectangle {
        id: pill
        property string text: ""
        property string tone: "dim"
        readonly property color c: root.toneColor(tone)
        implicitWidth: pillText.implicitWidth + 14
        implicitHeight: 22
        radius: 11
        color: Qt.rgba(c.r, c.g, c.b, 0.16)
        Text { textFormat: Text.PlainText;
            id: pillText
            anchors.centerIn: parent
            text: Logic.clean(pill.text)
            color: pill.c
            font.family: root.sans
            font.pixelSize: root.px(12)
            font.weight: Font.DemiBold
        }
    }

    /// A tick box with its words.
    component Tick: RowLayout {
        id: tick
        property bool checked: false
        property string label: ""
        property bool alarming: false
        signal toggled()
        spacing: 8
        Rectangle {
            width: 18; height: 18; radius: 4; border.color: root.ink
            color: tick.checked ? (tick.alarming ? root.alarm : root.brass) : "transparent"
            Text { textFormat: Text.PlainText; anchors.centerIn: parent; visible: tick.checked; text: "✓"; color: root.slate; font.family: root.sans; font.pixelSize: root.px(13); font.weight: Font.Bold }
            MouseArea { anchors.fill: parent; cursorShape: Qt.PointingHandCursor; onClicked: tick.toggled() }
        }
        Text { textFormat: Text.PlainText; Layout.fillWidth: true; wrapMode: Text.Wrap; text: tick.label; color: root.ink; font.family: root.sans; font.pixelSize: root.px(13)
            MouseArea { anchors.fill: parent; cursorShape: Qt.PointingHandCursor; onClicked: tick.toggled() } }
    }

    /// A field with its label above it.
    component Labelled: ColumnLayout {
        property string label: ""
        property string help: ""
        Layout.fillWidth: true
        spacing: 3
        Text { textFormat: Text.PlainText; text: parent.label; color: root.ink; font.family: root.sans; font.pixelSize: root.px(13); font.weight: Font.DemiBold }
        Text { textFormat: Text.PlainText; visible: parent.help !== ""; Layout.fillWidth: true; wrapMode: Text.Wrap; text: parent.help; color: root.dim; font.family: root.sans; font.pixelSize: root.px(12) }
    }

    // ── Screen ──────────────────────────────────────────────────────────
    Rectangle { anchors.fill: parent; color: root.slate }

    ColumnLayout {
        anchors.fill: parent
        anchors.margins: 20
        spacing: 14

        RowLayout {
            Layout.fillWidth: true
            spacing: 10
            Text { textFormat: Text.PlainText; text: "Registry"; color: root.ink; font.family: root.sans; font.pixelSize: root.px(24); font.weight: Font.Bold }
            Text { textFormat: Text.PlainText;
                Layout.fillWidth: true
                text: root.config && root.config.registry ? "apps and programs · registry " + Logic.shortId(root.config.registry) + " on " + Logic.clean(root.config.sequencer) : ""
                color: root.dim; font.family: root.sans; font.pixelSize: root.px(13); elide: Text.ElideRight
            }
            Action { label: "+ Add"; strong: true; enabledNow: !!(root.config && root.config.registry) && root.unifiedOk; onPressed: root.startAdd() }
            Action { label: root.settingsOpen ? "Close settings" : "Settings"; onPressed: root.settingsOpen = !root.settingsOpen }
        }
        Text { textFormat: Text.PlainText
            Layout.fillWidth: true
            visible: !!(root.config && root.config.note)
            text: root.config && root.config.note ? Logic.clean(root.config.note) : ""
            color: root.dim; font.family: root.sans; font.pixelSize: root.px(13); wrapMode: Text.WordWrap
        }

        // Settings: which sequencer and registry the module reads.
        Rectangle {
            visible: root.settingsOpen
            Layout.fillWidth: true
            implicitHeight: settingsCol.implicitHeight + 24
            radius: 8; color: root.card; border.color: root.line
            ColumnLayout {
                id: settingsCol
                anchors.fill: parent; anchors.margins: 12; spacing: 8
                Text { textFormat: Text.PlainText; Layout.fillWidth: true; wrapMode: Text.Wrap; color: root.ink; font.family: root.sans; font.pixelSize: root.px(13)
                       text: "Sequencer: " + Logic.clean(root.config ? root.config.sequencer : "") + "\nRegistry: " + Logic.clean(root.config && root.config.registry ? root.config.registry : "(none)") }
                Text { textFormat: Text.PlainText; Layout.fillWidth: true; wrapMode: Text.Wrap; color: root.dim; font.family: root.sans; font.pixelSize: root.px(12)
                       text: "The sequencer and the registry decide what every app is told and where changes are signed, so only the host sets them: logosctl call program_registry config_set, or ~/.config/lez-registry/module.json." }
            }
        }

        RowLayout {
            Layout.fillWidth: true
            spacing: 8
            // The one list narrowed as you search (what is loaded; More loads older entries).
            // An older module searches the chain by name instead.
            Field { id: searchField; Layout.fillWidth: true; placeholder: root.unifiedOk ? "Search name, title, LNS name, tag or author" : "Search by name"
                    onAccepted: { root.query = text.trim(); if (!root.unifiedOk) root.loadList(false) } }
            Action { label: "Search"; strong: true; onPressed: { root.query = searchField.text.trim(); if (!root.unifiedOk) root.loadList(false) } }
            Action { label: "Clear"; visible: root.query !== ""; onPressed: { searchField.text = ""; root.query = ""; if (!root.unifiedOk) root.loadList(false) } }
        }

        // The filter pills over the one list.
        RowLayout {
            visible: root.unifiedOk
            Layout.fillWidth: true
            spacing: 6
            Repeater {
                model: Logic.FILTERS
                Action { required property var modelData; label: modelData.label; strong: root.filter === modelData.key; onPressed: root.setFilter(modelData.key) }
            }
            Field { id: mineField; visible: root.filter === "mine"; Layout.fillWidth: true; monospace: true; text: root.myAccount
                    placeholder: "your account (the one your lezreg wallet signs with)"
                    onAccepted: { root.myAccount = text.trim(); root.loadList(false) } }
            Action { visible: root.filter === "mine"; label: "Show mine"; onPressed: { root.myAccount = mineField.text.trim(); root.loadList(false) } }
            Item { Layout.fillWidth: root.filter !== "mine" }
        }

        // Requests from other apps: in their own scroll area, so long ones can't push the
        // browser (and its buttons) off the screen.
        Flickable {
            id: reqFlick
            visible: root.requests.length > 0
            Layout.fillWidth: true
            Layout.preferredHeight: Math.min(reqColumn.implicitHeight, 280)
            clip: true
            contentWidth: width
            contentHeight: reqColumn.implicitHeight
            boundsBehavior: Flickable.StopAtBounds
            ColumnLayout {
                id: reqColumn
                width: reqFlick.width
                spacing: 8
        Repeater {
            model: root.requests
            Rectangle {
                required property var modelData
                Layout.fillWidth: true
                implicitHeight: reqCol.implicitHeight + 20
                radius: 8; color: Qt.rgba(root.brass.r, root.brass.g, root.brass.b, 0.12); border.color: root.brass
                ColumnLayout {
                    id: reqCol
                    anchors.fill: parent; anchors.margins: 10; spacing: 4
                    Text { textFormat: Text.PlainText;
                        Layout.fillWidth: true
                        text: Logic.requestTitle(modelData)
                        color: root.ink; wrapMode: Text.Wrap; font.family: root.sans; font.pixelSize: root.px(14); font.weight: Font.DemiBold
                    }
                    Repeater {
                        model: Logic.changeLines(modelData.change)
                        Text { textFormat: Text.PlainText; required property var modelData; Layout.fillWidth: true; text: modelData; color: root.dim; wrapMode: Text.Wrap; font.family: root.sans; font.pixelSize: root.px(13) }
                    }
                    RowLayout {
                        spacing: 8
                        Action { label: "Approve and sign"; enabledNow: root.armed; strong: true; grave: !!(modelData.change && modelData.change.summary && modelData.change.summary.irreversible); onPressed: root.answerRequest(modelData.request, true) }
                        Action { label: "Refuse"; onPressed: root.answerRequest(modelData.request, false) }
                    }
                }
            }
        }
            }
        }

        Text { textFormat: Text.PlainText;
            visible: root.notice !== ""
            Layout.fillWidth: true
            text: Logic.clean(root.notice); color: root.brass; wrapMode: Text.Wrap; font.family: root.sans; font.pixelSize: root.px(13)
        }

        RowLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            spacing: 16

            // The list.
            Rectangle {
                Layout.preferredWidth: 420
                Layout.fillHeight: true
                radius: 8; color: root.card; border.color: root.line
                ColumnLayout {
                    anchors.fill: parent; anchors.margins: 10; spacing: 6
                    Text { textFormat: Text.PlainText;
                        text: root.loading ? "Reading the registry…" : root.problem !== "" ? Logic.clean(root.problem)
                              : root.query !== "" ? root.shown.length + " matching “" + Logic.clean(root.query) + "”" + (root.next !== "" ? " so far (More reads older entries)" : "")
                              : root.filter !== "all" ? root.shown.length + " shown" + (root.next !== "" ? " so far (More reads older entries)" : "")
                              : root.items.length + " of " + root.total + " entries, newest first"
                        color: root.problem !== "" ? root.alarm : root.dim
                        wrapMode: Text.Wrap; Layout.fillWidth: true
                        font.family: root.sans; font.pixelSize: root.px(13)
                    }
                    ListView {
                        id: list
                        Layout.fillWidth: true
                        Layout.fillHeight: true
                        clip: true
                        spacing: 4
                        model: root.shown
                        delegate: Rectangle {
                            required property var modelData
                            width: list.width
                            height: 58
                            radius: 6
                            color: root.selected && root.selected.address === modelData.address ? root.raised : rowArea.containsMouse ? Qt.rgba(root.raised.r, root.raised.g, root.raised.b, 0.6) : "transparent"
                            ColumnLayout {
                                anchors.fill: parent; anchors.margins: 8; spacing: 2
                                RowLayout {
                                    spacing: 8
                                    Text { textFormat: Text.PlainText;
                                        Layout.maximumWidth: list.width * 0.5
                                        elide: Text.ElideRight
                                        text: Logic.clean(modelData.title + (modelData.version ? "  v" + modelData.version : ""))
                                        color: root.ink; font.family: root.sans; font.pixelSize: root.px(15); font.weight: Font.DemiBold
                                    }
                                    Repeater {
                                        model: Logic.rowPills(modelData)
                                        Pill { required property var modelData; text: modelData.text; tone: modelData.tone }
                                    }
                                }
                                Text { textFormat: Text.PlainText;
                                    text: Logic.rowSubtitle(modelData)
                                    elide: Text.ElideRight; Layout.fillWidth: true
                                    color: root.dim; font.family: root.mono; font.pixelSize: root.px(12)
                                }
                            }
                            MouseArea { id: rowArea; anchors.fill: parent; hoverEnabled: true; cursorShape: Qt.PointingHandCursor; onClicked: root.open(modelData) }
                        }
                    }
                    Text { textFormat: Text.PlainText;
                        visible: !root.loading && root.problem === "" && root.shown.length === 0
                        Layout.fillWidth: true; wrapMode: Text.Wrap
                        text: root.next !== "" ? "Nothing here on this page: More reads older entries." : root.filter === "verified" ? "No entry is verified yet: a verified app's LNS name, repository and release files all agree." : "Nothing matches."
                        color: root.dim; font.family: root.sans; font.pixelSize: root.px(13)
                    }
                    Action { visible: root.next !== "" && (root.unifiedOk || root.query === ""); label: "More"; onPressed: root.loadList(true) }
                    Action { visible: !root.loading && root.problem !== ""; label: "Retry"; onPressed: root.loadList(false) }
                }
            }

            // The entry.
            Rectangle {
                Layout.fillWidth: true
                Layout.fillHeight: true
                radius: 8; color: root.card; border.color: root.line
                Text { textFormat: Text.PlainText;
                    visible: !root.selected && !root.adding
                    anchors.centerIn: parent
                    text: "Pick an entry to see what the registry says about it, or + Add one."
                    color: root.dim; font.family: root.sans; font.pixelSize: root.px(14)
                }
                Flickable {
                    visible: !!root.selected && !root.adding
                    anchors.fill: parent
                    anchors.margins: 14
                    clip: true
                    contentHeight: detail.implicitHeight
                    ColumnLayout {
                        id: detail
                        width: parent.width
                        spacing: 8
                        readonly property var u: root.selected
                        readonly property var e: u ? u.entry : null
                        readonly property string kind: u ? u.kind : ""
                        readonly property bool isApp: !!(u && (u.isPureApp || u.verdict || u.lnsName || u.descriptor))
                        readonly property bool hasProgram: !!(u && u.hasProgram)
                        // The live check when it has run, else the list's verdict.
                        readonly property var verdict: root.claim ? root.claim : u ? u.verdict : null

                        RowLayout {
                            spacing: 10
                            Layout.fillWidth: true
                            Text { textFormat: Text.PlainText; text: detail.u ? Logic.clean(detail.u.title) : ""; color: root.ink; font.family: root.sans; font.pixelSize: root.px(22); font.weight: Font.Bold }
                            Text { textFormat: Text.PlainText; text: detail.u && detail.u.version ? "v" + Logic.clean(detail.u.version) : ""; color: root.dim; font.family: root.sans; font.pixelSize: root.px(18) }
                            Repeater {
                                model: detail.u ? Logic.rowPills(detail.u) : []
                                Pill { required property var modelData; text: modelData.text; tone: modelData.tone }
                            }
                            Text { textFormat: Text.PlainText;
                                visible: !!(root.label && root.label.verified)
                                text: "✓ verified here"
                                color: root.good; font.family: root.sans; font.pixelSize: root.px(13); font.weight: Font.DemiBold
                            }
                        }
                        Text { textFormat: Text.PlainText;
                            Layout.fillWidth: true
                            visible: detail.hasProgram
                            text: Logic.kindBadge(detail.kind).note
                            color: root.dim; wrapMode: Text.Wrap; font.family: root.sans; font.pixelSize: root.px(12)
                        }
                        Text { textFormat: Text.PlainText;
                            Layout.fillWidth: true
                            visible: !!(detail.e && detail.e.description)
                            text: detail.e ? Logic.clean(detail.e.description) : ""
                            color: root.ink; wrapMode: Text.Wrap; font.family: root.sans; font.pixelSize: root.px(14)
                        }

                        // An app: the three checks, and which one decided.
                        Rectangle {
                            id: checkCard
                            visible: detail.isApp
                            Layout.fillWidth: true
                            implicitHeight: checkCol.implicitHeight + 16
                            radius: 6; color: root.slate; border.color: root.line
                            readonly property var badge: Logic.verdictBadge(Logic.shownStatus(detail.verdict, detail.u))
                            ColumnLayout {
                                id: checkCol
                                anchors.fill: parent; anchors.margins: 8; spacing: 5
                                RowLayout {
                                    spacing: 8
                                    Text { textFormat: Text.PlainText; text: "Three checks"; color: root.ink; font.family: root.sans; font.pixelSize: root.px(15); font.weight: Font.DemiBold }
                                    Pill { text: checkCard.badge.text; tone: checkCard.badge.tone }
                                    Text { textFormat: Text.PlainText; text: root.claimBusy ? "checking…" : root.claim ? "checked just now" : "from the list"; color: root.dim; font.family: root.sans; font.pixelSize: root.px(12) }
                                }
                                Text { textFormat: Text.PlainText; Layout.fillWidth: true; wrapMode: Text.Wrap; text: checkCard.badge.note; color: root.dim; font.family: root.sans; font.pixelSize: root.px(12) }
                                Text { textFormat: Text.PlainText;
                                    readonly property string line: Logic.failedLine(detail.verdict, detail.u)
                                    visible: line !== ""
                                    Layout.fillWidth: true; wrapMode: Text.Wrap
                                    text: line
                                    color: detail.verdict && detail.verdict.status === "mismatch" ? root.alarm : root.ink
                                    font.family: root.sans; font.pixelSize: root.px(13); font.weight: Font.DemiBold
                                }
                                Text { textFormat: Text.PlainText; visible: !detail.verdict; Layout.fillWidth: true; wrapMode: Text.Wrap
                                       text: "This entry names no LNS name, so no check can pass: it shows as Listed."; color: root.dim; font.family: root.sans; font.pixelSize: root.px(13) }
                                Repeater {
                                    model: Logic.legRows(detail.verdict)
                                    RowLayout {
                                        required property var modelData
                                        Layout.fillWidth: true
                                        spacing: 8
                                        Text { textFormat: Text.PlainText; text: modelData.state === "passed" ? "✓" : modelData.state === "failed" ? (modelData.failed ? "✗" : "!") : "·"
                                               color: modelData.state === "passed" ? root.good : modelData.state === "failed" ? root.alarm : root.dim
                                               font.family: root.sans; font.pixelSize: root.px(14); font.weight: Font.Bold; Layout.alignment: Qt.AlignTop }
                                        Text { textFormat: Text.PlainText; text: modelData.label; color: root.ink; font.family: root.sans; font.pixelSize: root.px(13); Layout.preferredWidth: 190; Layout.alignment: Qt.AlignTop
                                               font.weight: modelData.failed ? Font.Bold : Font.Normal }
                                        Text { textFormat: Text.PlainText; text: modelData.text + (modelData.failed ? "  ← this check decided" : ""); color: modelData.failed ? root.ink : root.dim
                                               wrapMode: Text.Wrap; Layout.fillWidth: true; font.family: root.sans; font.pixelSize: root.px(13) }
                                    }
                                }
                                Text { textFormat: Text.PlainText;
                                    readonly property string line: Logic.fetchedLine(root.claim)
                                    visible: line !== ""; Layout.fillWidth: true; wrapMode: Text.Wrap
                                    text: line; color: root.dim; font.family: root.sans; font.pixelSize: root.px(12) }
                                Repeater {
                                    model: Logic.claimLines(root.claim)
                                    Text { textFormat: Text.PlainText; required property var modelData; Layout.fillWidth: true; wrapMode: Text.Wrap; text: modelData; color: root.ink
                                           font.family: modelData.indexOf("  ") === 0 ? root.mono : root.sans; font.pixelSize: root.px(13) }
                                }
                                RowLayout {
                                    Layout.fillWidth: true
                                    spacing: 8
                                    Field { id: claimLgxField; Layout.fillWidth: true; monospace: true; text: root.claimLgx; placeholder: "downloaded .lgx on this machine (optional: checks the release files)"
                                            onAccepted: { root.claimLgx = text; root.checkNow() } }
                                    Action { label: root.claimBusy ? "Checking…" : "Check now"; enabledNow: !root.claimBusy && !!(detail.u && detail.u.lnsName)
                                             onPressed: { root.claimLgx = claimLgxField.text; root.checkNow(true) } }
                                    Action { label: "Copy lns://"; visible: !!(detail.u && detail.u.lnsName); onPressed: root.copyText("lns://" + detail.u.lnsName) }
                                }
                            }
                        }
                        // What the app's descriptor (lezreg-app/1 on Logos Storage) says.
                        Repeater {
                            model: detail.u ? Logic.descriptorRows(detail.u.descriptor) : []
                            Row2 { required property var modelData; key: modelData.key; value: modelData.value }
                        }
                        Text { textFormat: Text.PlainText;
                            visible: detail.isApp && !(detail.u && detail.u.descriptor)
                            Layout.fillWidth: true; wrapMode: Text.Wrap
                            text: "Its descriptor (title, release files, platforms) could not be read from Logos Storage here: these are the entry's own fields."
                            color: root.dim; font.family: root.sans; font.pixelSize: root.px(12)
                        }

                        // Is the entry still about the code that runs?
                        Text { textFormat: Text.PlainText;
                            readonly property var f: Logic.freshnessText(root.resolved ? root.resolved.freshness : null)
                            visible: detail.hasProgram && f.text !== ""
                            text: f.text
                            color: f.tone === "good" ? root.good : f.tone === "warn" ? root.brass : root.dim
                            font.family: root.sans; font.pixelSize: root.px(13); font.weight: Font.DemiBold
                        }
                        Row2 { key: detail.u && detail.u.isPureApp ? "Derived app ID" : "Program"; value: detail.e ? detail.e.program : detail.u ? detail.u.program : ""; monospace: true }
                        Row2 { key: "Entry"; value: root.selected ? root.selected.address : ""; monospace: true }
                        Row2 { key: "Author (proven)"; value: detail.e ? detail.e.author : ""; monospace: true }
                        Row2 { key: "Author label"; visible: !!(detail.e && detail.e.author_label); value: detail.e ? detail.e.author_label + "  (unproven text)" : ""; tone: root.dim }
                        Row2 { key: "Tags"; visible: !!(detail.e && detail.e.tags && detail.e.tags.length); value: detail.e && detail.e.tags ? detail.e.tags.join(", ") : "" }
                        Row2 { key: "Revision"; value: detail.e ? detail.e.revision + (detail.e.frozen ? "  (frozen)" : "") + (detail.e.born_with_deploy ? "  · born with its deploy" : "") : "" }
                        Row2 { key: "Registered"; value: detail.e ? Logic.when(detail.e.registered_at) : "" }
                        Row2 { key: "Updated"; value: detail.e ? Logic.when(detail.e.updated_at) : "" }
                        Row2 {
                            visible: detail.hasProgram
                            key: "Code"
                            value: root.resolved && root.resolved.header ? (root.resolved.header.immutable ? "immutable" : "upgradeable by its header key") + ", image " + root.resolved.header.image_id.slice(0, 16) + "…" : "no program deployed"
                            monospace: false
                        }
                        Row2 { key: "Source"; visible: !!(detail.e && detail.e.source); value: detail.e && detail.e.source ? (detail.e.source.repo || "archive on Storage") + (detail.e.source.commit ? " @ " + detail.e.source.commit.slice(0, 12) : "") : ""; monospace: true }
                        Row2 {
                            visible: detail.hasProgram
                            key: "Verified here"
                            value: root.label ? (root.label.verified ? "yes: this machine rebuilt the running code from its source" : "no (run `lezreg verify " + Logic.shortId(detail.e ? detail.e.program : "") + " --mark`)") : "…"
                            tone: root.label && root.label.verified ? root.good : root.dim
                        }
                        Row2 {
                            key: "Community"
                            visible: detail.hasProgram && detail.kind === "deployer"
                            value: root.community.length ? root.community.length + " community entr" + (root.community.length === 1 ? "y" : "ies") + " for this program" : "none"
                            tone: root.dim
                        }

                        // The IDL, or why it can't be shown.
                        Rectangle {
                            visible: detail.hasProgram
                            Layout.fillWidth: true
                            implicitHeight: idlCol.implicitHeight + 16
                            radius: 6; color: root.slate; border.color: root.line
                            readonly property var s: Logic.idlSummary(root.idl)
                            ColumnLayout {
                                id: idlCol
                                anchors.fill: parent; anchors.margins: 8; spacing: 4
                                Text { textFormat: Text.PlainText;
                                    Layout.fillWidth: true
                                    text: root.idl ? parent.parent.s.text : "Fetching the IDL from Logos Storage…"
                                    color: parent.parent.s.ok ? root.ink : root.dim
                                    wrapMode: Text.Wrap; font.family: root.sans; font.pixelSize: root.px(13)
                                }
                                Text { textFormat: Text.PlainText;
                                    Layout.fillWidth: true
                                    visible: parent.parent.s.instructions.length > 0
                                    text: parent.parent.s.instructions.join("  ·  ")
                                    color: root.dim; wrapMode: Text.Wrap; font.family: root.mono; font.pixelSize: root.px(12)
                                }
                            }
                        }

                        // Spending on a sequencer that is not on this machine needs an explicit yes.
                        Rectangle {
                            visible: root.remote
                            Layout.fillWidth: true
                            implicitHeight: remoteRow.implicitHeight + 12
                            radius: 6; color: "transparent"; border.color: root.remoteOk ? root.alarm : root.line
                            RowLayout {
                                id: remoteRow
                                anchors.fill: parent; anchors.margins: 6; spacing: 8
                                Rectangle {
                                    width: 18; height: 18; radius: 4; border.color: root.ink; color: root.remoteOk ? root.alarm : "transparent"
                                    MouseArea { anchors.fill: parent; cursorShape: Qt.PointingHandCursor; onClicked: root.remoteOk = !root.remoteOk }
                                }
                                Text { textFormat: Text.PlainText; Layout.fillWidth: true; wrapMode: Text.Wrap; color: root.ink; font.family: root.sans; font.pixelSize: root.px(13)
                                       text: "Changes here spend real funds on " + Logic.clean(root.config ? root.config.sequencer : "") }
                            }
                        }

                        // Author tools: prepared by the module, signed by your lezreg wallet.
                        Text { textFormat: Text.PlainText; text: "If your lezreg wallet is this entry's author"; color: root.ink; font.family: root.sans; font.pixelSize: root.px(15); font.weight: Font.DemiBold; Layout.topMargin: 8 }
                        RowLayout {
                            Layout.fillWidth: true
                            spacing: 8
                            Field { id: versionField; Layout.preferredWidth: 120; text: root.editVersion; placeholder: "version" }
                            Field { id: descField; Layout.fillWidth: true; text: root.editDescription; placeholder: "description" }
                            Action {
                                label: "Update…"
                                enabledNow: !!detail.e && !detail.e.frozen
                                onPressed: root.prepare("prepare_update", { version: versionField.text.trim(), description: descField.text })
                            }
                            Action { label: "Freeze…"; grave: true; enabledNow: !!detail.e && !detail.e.frozen; onPressed: root.prepare("prepare_freeze", {}) }
                        }

                        // The confirm sheet.
                        Rectangle {
                            visible: !!root.change && !root.addSheet
                            Layout.fillWidth: true
                            implicitHeight: sheet.implicitHeight + 20
                            radius: 8; color: Qt.rgba(root.brass.r, root.brass.g, root.brass.b, 0.12); border.color: root.brass
                            ColumnLayout {
                                id: sheet
                                anchors.fill: parent; anchors.margins: 10; spacing: 4
                                Repeater {
                                    model: Logic.changeLines(root.change)
                                    Text { textFormat: Text.PlainText; required property var modelData; Layout.fillWidth: true; text: modelData; color: root.ink; wrapMode: Text.Wrap; font.family: root.sans; font.pixelSize: root.px(13) }
                                }
                                RowLayout {
                                    spacing: 8
                                    Action { label: "Sign and send"; enabledNow: root.armed; strong: true; grave: !!(root.change && root.change.summary && root.change.summary.irreversible); onPressed: root.submitChange() }
                                    Action { label: "Cancel"; onPressed: root.change = null }
                                }
                            }
                        }
                        Text { textFormat: Text.PlainText;
                            visible: !!root.job
                            Layout.fillWidth: true
                            text: Logic.jobText(root.job)
                            color: root.job && root.job.state === "failed" ? root.alarm : root.job && root.job.state === "applied" ? root.good : root.dim
                            wrapMode: Text.Wrap; font.family: root.sans; font.pixelSize: root.px(13)
                        }
                        // The reusable label, as another module would show this program.
                        RowLayout {
                            visible: detail.hasProgram
                            spacing: 8
                            Layout.topMargin: 8
                            Text { textFormat: Text.PlainText; text: "As other apps show it:"; color: root.dim; font.family: root.sans; font.pixelSize: root.px(12) }
                            RegistryLabel {
                                bridge: root.bridgeReady ? logos : null
                                programId: detail.e ? detail.e.program : ""
                                pixelSize: root.px(13)
                                fontFamily: root.sans
                                textColor: root.ink
                                quietColor: root.dim
                                verifiedColor: root.good
                                warnColor: root.brass
                            }
                        }
                    }
                }

                // + Add: one screen, one approval. Everything shown comes from the module's plan.
                Flickable {
                    id: addFlick
                    visible: root.adding
                    onContentHeightChanged: if (root.addFollow) contentY = Math.max(0, contentHeight - height)
                    onMovementStarted: root.addFollow = false
                    anchors.fill: parent
                    anchors.margins: 14
                    clip: true
                    contentHeight: addCol.implicitHeight
                    ColumnLayout {
                        id: addCol
                        width: parent.width
                        spacing: 10

                        RowLayout {
                            Layout.fillWidth: true
                            Text { textFormat: Text.PlainText; Layout.fillWidth: true; text: "Add an app or a program"; color: root.ink; font.family: root.sans; font.pixelSize: root.px(22); font.weight: Font.Bold }
                            Action { label: "Close"; onPressed: { root.adding = false; root.change = null; root.addSheet = false } }
                        }
                        Text { textFormat: Text.PlainText; Layout.fillWidth: true; wrapMode: Text.Wrap; color: root.dim; font.family: root.sans; font.pixelSize: root.px(13)
                               text: "One list: an entry is an app, a program, or both. Fill this in, preview what would be written, then approve once. Your lezreg wallet signs; nothing is sent before you approve." }

                        Labelled {
                            label: "Repository"
                            help: "Its public https:// address. The entry links it; the checks compare its metadata.json and release files with the LNS name."
                            Field { id: repoField; Layout.fillWidth: true; monospace: true; text: root.addRepo; placeholder: "https://github.com/owner/repo"
                                    onAccepted: { root.addRepo = text.trim(); if (root.addModule === "") root.addModule = Logic.suggestModule(root.addRepo) } }
                        }
                        Labelled {
                            label: "Module name"
                            help: "The `name` in the module's metadata.json (for example bosphorus_ui). Guessed from the repository: check it."
                            RowLayout {
                                Layout.fillWidth: true
                                Field { id: moduleField; Layout.fillWidth: true; monospace: true; text: root.addModule; placeholder: "module_name"; onAccepted: root.addModule = text.trim() }
                                Action { label: "Guess from repository"; onPressed: { root.addRepo = repoField.text.trim(); root.addModule = Logic.suggestModule(root.addRepo); moduleField.text = root.addModule } }
                            }
                        }
                        Labelled {
                            label: "Your account"
                            help: "The account your lezreg wallet signs with: it publishes the entry and pays its fee."
                            Field { id: accountField; Layout.fillWidth: true; monospace: true; text: root.myAccount; placeholder: "your account id"; onAccepted: root.myAccount = text.trim() }
                        }
                        Labelled {
                            label: "LEZ program id (optional)"
                            help: "Leave it empty for an app with no LEZ program of its own: its entry then sits at the app ID derived from its module name."
                            Field { id: programField; Layout.fillWidth: true; monospace: true; text: root.addProgram; placeholder: "program id, or empty"; onAccepted: root.addProgram = text.trim() }
                            Tick { visible: programField.text.trim() !== ""; Layout.fillWidth: true; checked: root.addDeployer; onToggled: root.addDeployer = !root.addDeployer
                                   label: "My wallet holds this program's header key (a deployer entry). Otherwise it is a community entry, written by you about the program." }
                        }
                        Labelled {
                            label: "Release package (optional)"
                            help: "A downloaded .lgx (or unpacked package folder) on this machine: its version, files, hashes and platforms go into the entry's descriptor."
                            Field { id: lgxField; Layout.fillWidth: true; monospace: true; text: root.addLgx; placeholder: "/path/to/module-1.0.0.lgx"; onAccepted: root.addLgx = text.trim() }
                        }

                        // The project's LNS name, checked inline. Names are registered in the Names Wallet.
                        Rectangle {
                            Layout.fillWidth: true
                            implicitHeight: nameCol.implicitHeight + 16
                            radius: 6; color: root.slate; border.color: root.line
                            ColumnLayout {
                                id: nameCol
                                anchors.fill: parent; anchors.margins: 8; spacing: 6
                                Tick { Layout.fillWidth: true; checked: root.addUseName; onToggled: root.addUseName = !root.addUseName
                                       label: "Name it: the project's LNS name (lns://<name>) is its publisher, and the entry's author label says so." }
                                RowLayout {
                                    visible: root.addUseName
                                    Layout.fillWidth: true
                                    spacing: 8
                                    Field { id: nameField; Layout.fillWidth: true; monospace: true; text: root.addName; placeholder: "alice"; onAccepted: { root.addName = text.trim(); root.checkName() } }
                                    Action { label: root.nameBusy ? "Checking…" : "Check name"; enabledNow: !root.nameBusy
                                             onPressed: { root.addName = nameField.text.trim(); root.addModule = moduleField.text.trim(); root.addRepo = repoField.text.trim(); root.checkName() } }
                                }
                                Text { textFormat: Text.PlainText; visible: root.addUseName && !!root.nameState; Layout.fillWidth: true; wrapMode: Text.Wrap
                                       text: root.nameState ? root.nameState.text : ""
                                       color: root.nameState && root.nameState.usable ? root.ink : root.brass; font.family: root.sans; font.pixelSize: root.px(13) }
                                // Not registered: hand the exact name to the Names Wallet.
                                RowLayout {
                                    visible: root.addUseName && !!root.nameState && root.nameState.state === "available"
                                    spacing: 8
                                    Action { label: "Copy “" + Logic.lnsNameText(root.addName) + "”"; onPressed: root.copyText(Logic.lnsNameText(root.addName)) }
                                    Action { label: "Open the Names Wallet"; strong: true; onPressed: root.openNamesWallet() }
                                }
                                Text { textFormat: Text.PlainText; visible: root.addUseName && !!root.nameState && root.nameState.state === "available"; Layout.fillWidth: true; wrapMode: Text.Wrap
                                       text: "Register it there (it takes about 15 minutes and a refundable deposit), then press Check name again. This app can't register names: only the Names Wallet signs for them."
                                       color: root.dim; font.family: root.sans; font.pixelSize: root.px(12) }
                                // Held in trust for this repository: the developer claims it.
                                Repeater {
                                    model: root.addUseName && root.nameState && root.nameState.state === "held" ? Logic.claimLines(root.nameCheck.value) : []
                                    Text { textFormat: Text.PlainText; required property var modelData; Layout.fillWidth: true; wrapMode: Text.Wrap; text: modelData; color: root.ink
                                           font.family: modelData.indexOf("  ") === 0 ? root.mono : root.sans; font.pixelSize: root.px(13) }
                                }
                            }
                        }

                        // Spending on a sequencer that is not on this machine needs an explicit yes.
                        Tick { visible: root.remote; Layout.fillWidth: true; alarming: true; checked: root.remoteOk; onToggled: root.remoteOk = !root.remoteOk
                               label: "This entry spends real funds on " + Logic.clean(root.config ? root.config.sequencer : "") }

                        RowLayout {
                            spacing: 8
                            Action {
                                label: root.planBusy ? "Preparing…" : "Preview"
                                strong: !root.plan
                                enabledNow: !root.planBusy
                                onPressed: {
                                    root.addRepo = repoField.text.trim(); root.addModule = moduleField.text.trim(); root.myAccount = accountField.text.trim()
                                    root.addProgram = programField.text.trim(); root.addLgx = lgxField.text.trim(); root.addName = nameField.text.trim()
                                    root.preparePlan()
                                }
                            }
                            Text { textFormat: Text.PlainText; text: "Nothing is sent: the module builds the entry, its descriptor and the stub site to show you."; color: root.dim; font.family: root.sans; font.pixelSize: root.px(12); Layout.fillWidth: true; wrapMode: Text.Wrap }
                        }

                        // The plan: what would be written, and the stub site at lns://<name>.
                        Rectangle {
                            visible: !!root.plan
                            Layout.fillWidth: true
                            implicitHeight: planCol.implicitHeight + 16
                            radius: 6; color: root.slate; border.color: root.line
                            ColumnLayout {
                                id: planCol
                                anchors.fill: parent; anchors.margins: 8; spacing: 4
                                Text { textFormat: Text.PlainText; text: "What would be written"; color: root.ink; font.family: root.sans; font.pixelSize: root.px(15); font.weight: Font.DemiBold }
                                Repeater {
                                    model: Logic.planLines(root.plan)
                                    Text { textFormat: Text.PlainText; required property var modelData; Layout.fillWidth: true; wrapMode: Text.WrapAtWordBoundaryOrAnywhere; text: modelData; color: root.ink; font.family: root.sans; font.pixelSize: root.px(13) }
                                }
                                Text { textFormat: Text.PlainText; Layout.topMargin: 6; visible: !!(root.plan && root.plan.stub_preview); text: "Stub site"; color: root.ink; font.family: root.sans; font.pixelSize: root.px(14); font.weight: Font.DemiBold }
                                Text { textFormat: Text.PlainText; visible: !!(root.plan && root.plan.stub_preview); Layout.fillWidth: true; wrapMode: Text.Wrap
                                       text: root.plan ? Logic.stubSummary(root.plan.stub_preview) + ". It links back to the entry above." : ""; color: root.dim; font.family: root.sans; font.pixelSize: root.px(13) }
                                Text { textFormat: Text.PlainText; visible: !!(root.plan && !root.plan.stub_preview); Layout.fillWidth: true; wrapMode: Text.Wrap
                                       text: "No stub site: the entry names no LNS name."; color: root.dim; font.family: root.sans; font.pixelSize: root.px(13) }
                                Action { visible: !!(root.plan && root.plan.stub_preview); label: root.stubOpen ? "Hide its HTML" : "Show its HTML (as text)"; onPressed: root.stubOpen = !root.stubOpen }
                                Repeater {
                                    model: root.stubOpen && root.plan ? Logic.stubLines(root.plan.stub_preview, 60) : []
                                    Text { textFormat: Text.PlainText; required property var modelData; Layout.fillWidth: true; wrapMode: Text.WrapAnywhere; text: modelData; color: root.dim; font.family: root.mono; font.pixelSize: root.px(11) }
                                }
                                Action { Layout.topMargin: 6; label: "Review and approve…"; strong: true; visible: !root.addSheet; onPressed: root.reviewPlan() }
                            }
                        }

                        // The one approval: every value signed, decoded by the module.
                        Rectangle {
                            visible: root.addSheet && !!root.change
                            Layout.fillWidth: true
                            implicitHeight: addSheetCol.implicitHeight + 20
                            radius: 8; color: Qt.rgba(root.brass.r, root.brass.g, root.brass.b, 0.12); border.color: root.brass
                            ColumnLayout {
                                id: addSheetCol
                                anchors.fill: parent; anchors.margins: 10; spacing: 4
                                Repeater {
                                    model: Logic.changeLines(root.change)
                                    Text { textFormat: Text.PlainText; required property var modelData; Layout.fillWidth: true; text: modelData; color: root.ink; wrapMode: Text.WrapAtWordBoundaryOrAnywhere; font.family: root.sans; font.pixelSize: root.px(13) }
                                }
                                RowLayout {
                                    spacing: 8
                                    Action { label: "Approve and sign"; enabledNow: root.armed; strong: true; onPressed: root.confirmPlan() }
                                    Action { label: "Cancel"; onPressed: { root.change = null; root.addSheet = false } }
                                }
                            }
                        }
                        Text { textFormat: Text.PlainText;
                            visible: !!root.job
                            Layout.fillWidth: true
                            text: Logic.jobText(root.job)
                            color: root.job && root.job.state === "failed" ? root.alarm : root.job && root.job.state === "applied" ? root.good : root.dim
                            wrapMode: Text.Wrap; font.family: root.sans; font.pixelSize: root.px(13)
                        }
                        RowLayout {
                            visible: root.uploadedLine !== ""
                            Layout.fillWidth: true
                            spacing: 8
                            Text { textFormat: Text.PlainText; Layout.fillWidth: true; wrapMode: Text.Wrap; text: root.uploadedLine
                                   color: root.dim; font.family: root.sans; font.pixelSize: root.px(12) }
                            Action { label: "Copy"; onPressed: root.copyText(root.uploadedLine) }
                        }
                    }
                }
            }
        }
    }
}
