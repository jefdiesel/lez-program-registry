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
// applies; colours come from the shared Logos theme. Below about 760 px of content the screen is
// one column: the list, and an opened entry or + Add takes the whole width with a Back button.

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
    // A notice belongs to the entry it was said on (a "Copied:" under Source): another entry clears it.
    onSelectedChanged: if (noticeWhere !== "top") notice = ""
    property var claim: null           // check_app for it: the live three-check verdict (module-fetched)
    property bool claimBusy: false
    property string claimLgx: ""       // a downloaded .lgx to check its release files against
    property string claimAccount: ""   // held-in-trust claim step 1 account (pre-filled from myAccount, editable)
    property var claimFileResult: null // check_claim_file reply for the open held-in-trust entry
    property bool claimFileBusy: false
    // The + Add form (right pane): one screen, one approval.
    property bool adding: false
    property string addRepo: ""
    property string addModule: ""
    property string addVersion: ""
    property string addDescription: ""
    property string addProgram: ""
    property bool addDeployer: false
    property string addLgx: ""
    property bool addUseName: true
    property string addName: ""
    property bool repoBusy: false
    property var repoFill: null        // inspect_repo result for + Add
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
    property bool gitSaving: false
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
    // Where the notice shows: next to the control that caused it ("top", "list", "detail",
    // "detail-check", "detail-author", "add-module", "add-name", "add-preview", "add-sheet").
    property string noticeWhere: "top"
    function say(text, where) { notice = text; noticeWhere = where || "top" }
    function unsay(where) { if (noticeWhere === where) notice = "" }

    // One column below this content width: the list, or the open entry / + Add with Back.
    readonly property bool narrow: width - 40 < 760
    readonly property bool paneOpen: !!selected || adding
    readonly property int listWidth: Math.round(Math.max(300, Math.min(420, (width - 40) * 0.4)))
    function back() { selected = null; adding = false; change = null; addSheet = false; if (noticeWhere !== "top" && noticeWhere !== "list") notice = "" }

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

    function setGit(enabled) {
        gitSaving = true
        unsay("settings")
        ask("config_set", [JSON.stringify({ git: !!enabled })], function(v) {
            config = v
            gitSaving = false
            say(v.git === false ? "Repository reads are off." : "Repository reads are on.", "settings")
            if (v.registry) loadList(false)
            if (selected && !adding) open(selected)
        }, function(e, code) {
            gitSaving = false
            say("Could not save setting: " + e + (code ? " (" + code + ")" : ""), "settings")
        })
    }

    function updateItemRepoLink(u, rl) {
        if (!u || !rl) return
        var i = items.indexOf(u)
        if (i >= 0) {
            var next = items.slice()
            next[i] = Logic.withRepoLink(u, rl)
            items = next
            if (selected === u) selected = next[i]
        } else if (selected === u) {
            selected = Logic.withRepoLink(u, rl)
        }
    }


    /// The list: list_unified (apps and programs, deduplicated, with verdicts), filtered by the
    /// pill. A search or a filter reads every page by itself (up to maxPages), so it covers the
    /// whole registry, not only what was loaded. With an older module, the plain list.
    property int listGen: 0            // a new list (filter, search, reload) makes older replies stale
    property int pagesRead: 0
    readonly property int maxPages: 40 // 1,000 entries; past that, More reads on
    function loadList(more) {
        if (!more) { listGen++; pagesRead = 0 }
        var gen = listGen
        var cursor = more ? next : ""
        loading = true
        problem = ""
        if (!unifiedOk) { loadLegacy(more); return }
        var o = Logic.listOptions(filter, cursor, myAccount)
        if (!o.ok) { loading = false; problem = o.error; if (!more) { items = []; next = ""; total = 0 } return }
        ask("list_unified", [JSON.stringify(o.options)], function(v) {
            if (gen !== root.listGen) return
            var got = (v.items || []).map(function(i) { return Logic.unified(i) })
            items = more ? items.concat(got) : got
            var cursorNext = v.next || ""
            next = cursorNext === cursor ? "" : cursorNext   // a cursor that doesn't move ends the read
            total = v.total || 0
            pagesRead++
            loading = false
            readRest()
        }, function(e, code) {
            if (gen !== root.listGen) return
            // An older program_registry has no list_unified: show the plain list, as before. A
            // timeout is not that (the list reads LNS names and descriptors and can be slow): it is
            // shown as a problem, and Retry asks again.
            if (code === "no_module" || /unknown method|no such method|method .*not found|not a method/i.test(e)) {
                unifiedOk = false
                say("This program_registry module is older than the one list of apps and programs: showing the plain list. Update it from the catalog for apps and their checks.", "top")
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
                if (v.truncated) say("The search looked at the newest " + v.scanned + " entries.", "list")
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

    /// While a search or filter is on, the rest of the registry is read page by page.
    function readRest() {
        if (unifiedOk && Logic.wantsAllPages(query, filter) && next !== "" && !loading && pagesRead < maxPages) loadList(true)
    }
    onQueryChanged: readRest()

    function searchFor(text) {
        query = String(text || "").trim()
        if (!unifiedOk) loadList(false)
    }

    function setFilter(key) {
        filter = key
        selected = null
        // No old list under "Reading the registry…": the pill shows what it found, or nothing.
        items = []; next = ""; total = 0
        loadList(false)
    }

    function open(u) {
        adding = false
        addSheet = false
        selected = u
        resolved = null; idl = null; label = null; community = []
        claim = null; claimBusy = false; claimLgx = ""
        claimAccount = myAccount; claimFileResult = null; claimFileBusy = false
        claimAccountField.text = myAccount
        change = null
        editVersion = u.entry ? u.entry.version : ""
        editDescription = u.entry ? u.entry.description : ""
        if (u.hasProgram && u.program) {
            ask("resolve_program", [u.program], function(v) {
                if (root.selected && root.selected.address === u.address) {
                    resolved = v
                    if (u.kind === "deployer" && v && v.repo_link) root.updateItemRepoLink(root.selected, v.repo_link)
                }
            }, function(e) { say(e, "detail") })
            ask("program_label", [u.program], function(v) { label = v }, function(e) {})
            ask("third_party_entries", [u.program], function(v) {
                if (root.selected && root.selected.address === u.address) {
                    community = v
                    if (u.kind === "community" && Array.isArray(v)) {
                        for (var k = 0; k < v.length; k++) {
                            if (v[k] && v[k].address === u.address && v[k].repo_link) {
                                root.updateItemRepoLink(root.selected, v[k].repo_link)
                                break
                            }
                        }
                    }
                }
            }, function(e) {})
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
            if (root.selected === u) { claimBusy = false; say("The check could not run: " + e + (code ? " (" + code + ")" : ""), "detail-check") }
        }, 60000)
    }

    /// Checks a held-in-trust entry's claim repository for `.well-known/lns-claim.txt` at HEAD.
    function checkClaimFile() {
        var u = selected
        if (!u || !u.address) return
        unsay("detail-trust")
        claimFileBusy = true
        claimFileResult = null
        ask("check_claim_file", [u.address], function(v) {
            if (root.selected !== u) return
            claimFileBusy = false
            claimFileResult = v
        }, function(e, code) {
            if (root.selected !== u) return
            claimFileBusy = false
            if (code === "no_module" || /unknown method|no such method|method .*not found|not a method/i.test(e)) {
                say("This program_registry module is older than claim-file checks. Update it from the catalog.", "detail-trust")
                return
            }
            say("Could not check the repository: " + e + (code ? " (" + code + ")" : ""), "detail-trust")
        }, 30000)
    }

    // ── + Add ───────────────────────────────────────────────────────────
    readonly property var addForm: ({ repo: addRepo, module: addModule, version: addVersion, description: addDescription, publisher: myAccount, program: addProgram, deployer: addDeployer,
                                      lgxPath: addLgx, useName: addUseName, lnsName: addName, allowRemote: remote && remoteOk })

    function startAdd() {
        addFollow = false
        guessHint = ""
        repoFill = null
        repoBusy = false
        addVersion = ""
        addDescription = ""
        if (noticeWhere !== "top") notice = ""
        selected = null
        change = null
        addSheet = false
        plan = null
        nameCheck = null
        stubOpen = false
        adding = true
    }

    /// Opens + Add pre-filled from a held-in-trust listing (repository, module, version, description).
    function startAddFromListing(u) {
        var pre = Logic.claimPrefill(u)
        var acct = Logic.accountText(claimAccount)
        startAdd()
        if (acct) { myAccount = acct; accountField.text = acct }
        addRepo = pre.repo; repoField.text = pre.repo
        addModule = pre.module; moduleField.text = pre.module
        addVersion = pre.version; addVersionField.text = pre.version
        addDescription = pre.description; addDescField.text = pre.description
        addProgram = ""; programField.text = ""
        addDeployer = false
        if (pre.lnsName) { addUseName = true; addName = pre.lnsName; nameField.text = pre.lnsName }
        formEdited()
    }

    function checkName() {
        var name = Logic.lnsNameText(addName)
        unsay("add-name")
        if (!name) { say("Type the project's LNS name first.", "add-name"); return }
        if (!Logic.isModuleName(addModule.trim())) { say("Type the module name first: the name check looks for that module's record.", "add-name"); return }
        nameBusy = true
        nameCheck = null
        var input = { module: addModule.trim(), lns_name: name }
        var r = Logic.parseRepoUrl(addRepo)
        if (r.ok) input.repo = r.url
        ask("check_claim", [JSON.stringify(input)], function(v) { nameCheck = { name: name, value: v }; nameBusy = false },
            function(e, code) { nameBusy = false; say("The name could not be checked: " + e + (code ? " (" + code + ")" : ""), "add-name") }, 60000)
    }

    readonly property var nameState: nameCheck && nameCheck.name === Logic.lnsNameText(addName) ? Logic.nameStatus(nameCheck.value, nameCheck.name, addModule.trim()) : null

    function preparePlan() {
        unsay("add-preview")
        plan = null
        change = null
        addSheet = false
        var why = Logic.addProblem(addForm)
        if (why) { say(why, "add-preview"); return }
        if (addUseName && !(nameState && nameState.usable)) {
            say("Check the LNS name first (it must be registered, and yours), or untick “Name it”.", "add-preview")
            return
        }
        if (remote && !remoteOk) {
            say("This sequencer (" + config.sequencer + ") is not on this machine: an entry there spends real funds. Tick the box first.", "add-preview")
            return
        }
        planBusy = true
        ask("plan_add", [JSON.stringify(Logic.addInput(addForm))], function(v) { plan = v; planBusy = false; Qt.callLater(scrollAddToEnd) },
            function(e, code) { planBusy = false; say(e + (code ? " (" + code + ")" : ""), "add-preview") }, 60000)
    }

    /// Preview: takes what is typed in the form, then asks for a plan.
    function previewPressed() {
        addRepo = repoField.text.trim(); addModule = moduleField.text.trim(); addVersion = addVersionField.text.trim(); addDescription = addDescField.text.trim(); myAccount = accountField.text.trim()
        addProgram = programField.text.trim(); addLgx = lgxField.text.trim(); addName = nameField.text.trim()
        preparePlan()
    }

    /// Reads `metadata.json` and `lezreg.toml` from the repository at HEAD to fill the form.
    function fillFromRepo() {
        unsay("add-repo")
        addRepo = repoField.text.trim()
        var parsed = Logic.parseRepoUrl(addRepo)
        if (!parsed.ok) { say(parsed.error, "add-repo"); return }
        repoBusy = true
        repoFill = null
        var payload = { repo: parsed.url }
        var curMod = moduleField.text.trim()
        if (Logic.isModuleName(curMod)) payload.module = curMod
        ask("inspect_repo", [JSON.stringify(payload)], function(v) {
            repoBusy = false
            var fill = Logic.repoFillResult(v)
            repoFill = fill
            if (fill.off) {
                say(fill.statusText, "add-repo")
                return
            }
            if (fill.module) { addModule = fill.module; moduleField.text = fill.module; guessHint = "" }
            if (fill.version) { addVersion = fill.version; addVersionField.text = fill.version }
            if (fill.description) { addDescription = fill.description; addDescField.text = fill.description }
            if (fill.program) { addProgram = fill.program; programField.text = fill.program }
            if (fill.lnsName && nameField.text.trim() === "") { addName = fill.lnsName; nameField.text = fill.lnsName }
            formEdited()
            say(fill.statusText, "add-repo")
        }, function(e, code) {
            repoBusy = false
            if (code === "no_module" || /unknown method|no such method|method .*not found|not a method/i.test(e)) {
                guessModule()
                say("This program_registry module is older than repository fill: guessed the name from the URL instead.", "add-repo")
                return
            }
            say("Could not read the repository: " + e + (code ? " (" + code + ")" : ""), "add-repo")
        }, 30000)
    }

    /// Anything typed or ticked in the form after a preview makes that preview stale: it goes,
    /// with its approval card, so "Review and approve" never signs what the form no longer says.
    function formEdited() {
        if (addSheet) { addSheet = false; change = null }
        plan = null
        unsay("add-preview")
    }
    onAddUseNameChanged: formEdited()
    // Withdrawn consent to spend real funds withdraws the plan made with it (0.3.3).
    onRemoteOkChanged: if (!remoteOk) formEdited()
    onAddDeployerChanged: formEdited()

    /// Guess from repository: the repository's name, with a hint saying where the real one is.
    property string guessHint: ""
    property string guessedModule: ""
    function guessModule() {
        addRepo = repoField.text.trim()
        addModule = Logic.suggestModule(addRepo)
        moduleField.text = addModule
        guessedModule = addModule
        guessHint = Logic.moduleGuessHint(addRepo, addModule)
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
        say("Putting the app descriptor and stub site on Logos Storage, then signing…", "add-sheet")
        // The uploads (Basecamp's Storage module) come first: a longer wait than a plain submit.
        ask("confirm_add", [JSON.stringify(p)], function(v) {
            unsay("add-sheet")
            uploadedLine = Logic.uploadedText(v.uploaded, p.stub_preview ? p.stub_preview.lns_name : "")
            job = v; pollJob()
        }, function(e, code) {
            say(e + (code ? " (" + code + ")" : ""), "add-sheet")
            // Storage could not take the files: nothing was signed and the module keeps the plan,
            // so it can be reviewed and confirmed again once Storage runs.
            if (code === "storage_failed") plan = p
        }, 120000)
    }

    // The Names Wallet registers names: its module signs only for that app, so the name is
    // handed over (copied) and the app opened.
    function copyText(text, where) {
        clipboard.text = text
        clipboard.selectAll()
        clipboard.copy()
        say("Copied: " + Logic.clean(text), where)
    }
    function openNamesWallet() {
        // Its first start can take up to a minute: said at once, so the press isn't silent (0.3.3).
        if (bridgeReady && logos.request) say("Opening the Names Wallet… (its first start can take up to a minute)", "add-name")
        if (bridgeReady && logos.request) logos.request("basecamp.apps.launch", { app: "names_ui" }, function(r) {
            if (!(r && r.ok === false)) { unsay("add-name"); return }
            say("Basecamp didn't open the Names Wallet (" + Logic.clean(String(r.error || "refused")) + "). Open it from Basecamp's apps, register the name there, then press Check name again.", "add-name")
        })
        else say("Open the Names Wallet from Basecamp's apps, register the name there, then press Check name again.", "add-name")
    }
    /// Opens this app's own pages, or a public https address (what Logic.linkUrl accepts), in the
    /// browser; anything else is refused with a notice where the button is.
    function openLink(url, where) {
        var u = Logic.openableUrl(url)
        if (!u) { say("This address can't be opened from here (only public https:// addresses): " + Logic.clean(url), where); return }
        var opened = false
        try { opened = Qt.openUrlExternally(u) } catch (e) { opened = false }
        // Basecamp's app sandbox can refuse to open web pages: then the address is copied instead.
        if (!opened) {
            clipboard.text = u; clipboard.selectAll(); clipboard.copy()
            say("Basecamp didn't open the page, so its address is copied: paste it into your browser. " + Logic.clean(u), where)
        }
    }
    TextEdit { id: clipboard; visible: false }

    function prepare(method, fields) {
        unsay("detail-author")
        var input = Object.assign({ entry: selected.address }, fields)
        // A sequencer that is not on this machine spends real funds: only when the person said so.
        if (remote) {
            if (!remoteOk) {
                say("This sequencer (" + config.sequencer + ") is not on this machine: changes there spend real funds. Tick the box first.", "detail-author")
                return
            }
            input.allow_remote = true
        }
        ask(method, [JSON.stringify(input)], function(v) { change = v }, function(e, code) { say(e + (code ? " (" + code + ")" : ""), "detail-author") })
    }

    function submitChange() {
        var c = change
        change = null
        remoteOk = false   // "spends real funds" is asked again for every change
        ask("submit", [JSON.stringify(c)], function(v) { job = v; pollJob() }, function(e, code) { say(e + (code ? " (" + code + ")" : ""), "detail-author") })
    }

    function pollJob() {
        if (!job || job.state !== "running") return
        ask("submit_status", [job.job], function(v) {
            job = v
            if (v.state === "running") jobTimer.start()
            else if (v.state === "applied") { if (selected && !adding) open(selected); else loadList(false) }
        }, function(e) { say(e, root.adding ? "add-sheet" : "detail-author") })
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
        }, function(e, code) { say(e + (code ? " (" + code + ")" : ""), "top"); loadRequests() })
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
        signal edited()
        implicitHeight: 34
        radius: 6
        color: root.slate
        border.width: 1
        border.color: input.activeFocus ? root.brass : root.line
        TextInput {
            id: input
            onTextEdited: field.edited()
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
            verticalAlignment: Text.AlignVCenter
            elide: Text.ElideRight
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

    /// A key and its value: side by side, or the key above the value in one column.
    component Row2: GridLayout {
        id: row2
        property string key: ""
        property string value: ""
        property bool monospace: false
        property color tone: root.ink
        Layout.fillWidth: true
        columns: root.narrow ? 1 : 2
        columnSpacing: 12
        rowSpacing: 1
        Text { textFormat: Text.PlainText; text: row2.key; color: root.dim; font.family: root.sans; font.pixelSize: root.px(13); Layout.preferredWidth: root.narrow ? -1 : 120; Layout.alignment: Qt.AlignTop }
        Text { textFormat: Text.PlainText; text: Logic.clean(row2.value); color: row2.tone; font.family: row2.monospace ? root.mono : root.sans; font.pixelSize: root.px(13); wrapMode: Text.WrapAnywhere; Layout.fillWidth: true }
    }

    /// The notice for one place, shown next to the control that caused it.
    component NoticeText: Text { textFormat: Text.PlainText
        property string at: "top"
        visible: root.notice !== "" && root.noticeWhere === at
        Layout.fillWidth: true
        text: Logic.clean(root.notice); color: root.brass; wrapMode: Text.Wrap; font.family: root.sans; font.pixelSize: root.px(13); font.weight: Font.DemiBold
    }

    /// A public https address: underlined, opens in the browser; Copy next to it.
    component LinkRow: GridLayout {
        id: linkRow
        property string key: ""
        property string url: ""
        property string after: ""      // plain words after the link (a commit)
        property string copyAt: "detail-source"
        Layout.fillWidth: true
        columns: root.narrow ? 1 : 2
        columnSpacing: 12
        rowSpacing: 1
        Text { textFormat: Text.PlainText; text: linkRow.key; color: root.dim; font.family: root.sans; font.pixelSize: root.px(13); Layout.preferredWidth: root.narrow ? -1 : 120; Layout.alignment: Qt.AlignTop }
        ColumnLayout {
            Layout.fillWidth: true
            spacing: 4
            Text { textFormat: Text.PlainText
                Layout.fillWidth: true
                text: Logic.clean(linkRow.url)
                color: root.brass; font.underline: true; font.family: root.mono; font.pixelSize: root.px(13); wrapMode: Text.WrapAnywhere
                MouseArea { anchors.fill: parent; cursorShape: Qt.PointingHandCursor; onClicked: root.openLink(linkRow.url, linkRow.copyAt) }
            }
            Text { textFormat: Text.PlainText; visible: linkRow.after !== ""; Layout.fillWidth: true; text: linkRow.after; color: root.dim; font.family: root.sans; font.pixelSize: root.px(12); wrapMode: Text.Wrap }
            Flow {
                Layout.fillWidth: true
                spacing: 8
                Action { label: "Open"; onPressed: root.openLink(linkRow.url, linkRow.copyAt) }
                Action { label: "Copy"; onPressed: root.copyText(linkRow.url, linkRow.copyAt) }
            }
            NoticeText { at: linkRow.copyAt }
        }
    }

    function toneColor(tone) { return tone === "good" ? root.good : tone === "warn" ? root.brass : tone === "bad" ? root.alarm : root.dim }

    /// A small state mark: words and a tone (shape and words, not colour alone).
    component Pill: Rectangle {
        id: pill
        property string text: ""
        property string tone: "dim"
        property real maxWidth: 100000    // a long pill elides instead of running past its row
        readonly property color c: root.toneColor(tone)
        implicitWidth: Math.min(pillText.implicitWidth + 14, maxWidth)
        width: implicitWidth
        implicitHeight: 22
        radius: 11
        color: Qt.rgba(c.r, c.g, c.b, 0.16)
        Text { textFormat: Text.PlainText;
            id: pillText
            anchors.fill: parent
            anchors.leftMargin: 7; anchors.rightMargin: 7
            horizontalAlignment: Text.AlignHCenter; verticalAlignment: Text.AlignVCenter
            elide: Text.ElideRight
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

        // The title row; in one column the buttons wrap under the title when they don't fit.
        RowLayout {
            visible: !root.narrow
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
        Flow {
            visible: root.narrow
            Layout.fillWidth: true
            spacing: 10
            Text { textFormat: Text.PlainText; text: "Registry"; color: root.ink; font.family: root.sans; font.pixelSize: root.px(24); font.weight: Font.Bold; height: 34; verticalAlignment: Text.AlignVCenter }
            Action { label: "+ Add"; strong: true; enabledNow: !!(root.config && root.config.registry) && root.unifiedOk; onPressed: root.startAdd() }
            Action { label: root.settingsOpen ? "Close settings" : "Settings"; onPressed: root.settingsOpen = !root.settingsOpen }
        }
        Text { textFormat: Text.PlainText
            visible: root.narrow && text !== ""
            Layout.fillWidth: true
            text: root.config && root.config.registry ? "apps and programs · registry " + Logic.shortId(root.config.registry) + " on " + Logic.clean(root.config.sequencer) : ""
            color: root.dim; font.family: root.sans; font.pixelSize: root.px(13); wrapMode: Text.WrapAnywhere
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
                Text { textFormat: Text.PlainText; Layout.fillWidth: true; wrapMode: Text.WrapAnywhere; color: root.ink; font.family: root.sans; font.pixelSize: root.px(13)
                       text: "Sequencer: " + Logic.clean(root.config ? root.config.sequencer : "") + "\nRegistry: " + Logic.clean(root.config && root.config.registry ? root.config.registry : "(none)") }
                Text { textFormat: Text.PlainText; Layout.fillWidth: true; wrapMode: Text.Wrap; color: root.dim; font.family: root.sans; font.pixelSize: root.px(12)
                       text: "The sequencer and the registry decide what every app is told and where changes are signed, so only the host sets them: logosctl call program_registry config_set, or ~/.config/lez-registry/module.json." }
                Tick {
                    Layout.fillWidth: true
                    checked: !root.config || root.config.git !== false
                    label: root.gitSaving ? "Saving…" : "Read source repositories (GitHub, GitLab, Codeberg)"
                    onToggled: if (!root.gitSaving) root.setGit(!(!root.config || root.config.git !== false))
                }
                Text { textFormat: Text.PlainText; Layout.fillWidth: true; wrapMode: Text.Wrap; color: root.dim; font.family: root.sans; font.pixelSize: root.px(12)
                       text: "Off: nothing is fetched from them. IDLs then come from Logos Storage only, and the repository checks show as off." }
                NoticeText { at: "settings" }
            }
        }

        // Search and filters belong to the list: in one column they show only with it.
        RowLayout {
            visible: !root.narrow || !root.paneOpen
            Layout.fillWidth: true
            spacing: 8
            // A search covers the whole registry: the list reads every page while it is on.
            // An older module searches the chain by name instead.
            Field { id: searchField; Layout.fillWidth: true; placeholder: root.unifiedOk ? "Search name, title, LNS name, tag or author" : "Search by name"
                    onAccepted: root.searchFor(text) }
            Action { label: "Search"; strong: true; onPressed: root.searchFor(searchField.text) }
            Action { label: "Clear"; visible: root.query !== ""; onPressed: { searchField.text = ""; root.searchFor("") } }
        }

        // The filter pills over the one list; they wrap in a narrow window.
        Flow {
            visible: root.unifiedOk && (!root.narrow || !root.paneOpen)
            Layout.fillWidth: true
            spacing: 6
            Repeater {
                model: Logic.FILTERS
                Action { required property var modelData; label: modelData.label; strong: root.filter === modelData.key; onPressed: root.setFilter(modelData.key) }
            }
        }
        RowLayout {
            visible: root.unifiedOk && root.filter === "mine" && (!root.narrow || !root.paneOpen)
            Layout.fillWidth: true
            spacing: 8
            Field { id: mineField; Layout.fillWidth: true; monospace: true; text: root.myAccount
                    placeholder: "your account (the one your lezreg wallet signs with)"
                    onAccepted: { root.myAccount = text.trim(); root.loadList(false) } }
            Action { label: "Show mine"; onPressed: { root.myAccount = mineField.text.trim(); root.loadList(false) } }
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
            flickableDirection: Flickable.VerticalFlick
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
                            Flow {
                                Layout.fillWidth: true
                                spacing: 8
                                Action { label: "Approve and sign"; enabledNow: root.armed; strong: true; grave: !!(modelData.change && modelData.change.summary && modelData.change.summary.irreversible); onPressed: root.answerRequest(modelData.request, true) }
                                Action { label: "Refuse"; onPressed: root.answerRequest(modelData.request, false) }
                            }
                        }
                    }
                }
            }
        }

        NoticeText { at: "top" }

        RowLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            spacing: 16

            // The list. In one column it hides while an entry or + Add is open.
            Rectangle {
                visible: !root.narrow || !root.paneOpen
                Layout.preferredWidth: root.narrow ? -1 : root.listWidth
                Layout.fillWidth: root.narrow
                Layout.fillHeight: true
                radius: 8; color: root.card; border.color: root.line
                readonly property var st: ({ loading: root.loading, problem: root.problem, query: root.query, filter: root.filter, shown: root.shown.length,
                                             items: root.items.length, total: root.total, next: root.next, all: root.unifiedOk })
                ColumnLayout {
                    anchors.fill: parent; anchors.margins: 10; spacing: 6
                    Text { textFormat: Text.PlainText;
                        text: Logic.listStatus(parent.parent.st)
                        color: root.problem !== "" ? root.alarm : root.dim
                        wrapMode: Text.Wrap; Layout.fillWidth: true
                        font.family: root.sans; font.pixelSize: root.px(13)
                    }
                    NoticeText { at: "list" }
                    Text { textFormat: Text.PlainText;
                        readonly property string line: Logic.emptyText(parent.parent.st)
                        visible: line !== ""
                        Layout.fillWidth: true; wrapMode: Text.Wrap
                        text: line
                        color: root.dim; font.family: root.sans; font.pixelSize: root.px(13)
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
                            height: rowCol.implicitHeight + 16
                            radius: 6
                            color: root.selected && root.selected.address === modelData.address ? root.raised : rowArea.containsMouse ? Qt.rgba(root.raised.r, root.raised.g, root.raised.b, 0.6) : "transparent"
                            ColumnLayout {
                                id: rowCol
                                anchors.left: parent.left; anchors.right: parent.right; anchors.top: parent.top; anchors.margins: 8
                                spacing: 3
                                // Name and version first (a long name elides, the version stays);
                                // the pills follow, on the next line when there's no room.
                                Flow {
                                    id: rowFlow
                                    Layout.fillWidth: true
                                    spacing: 8
                                    Text { textFormat: Text.PlainText;
                                        width: Math.min(implicitWidth, rowFlow.width - (rowVersion.visible ? rowVersion.implicitWidth + 8 : 0))
                                        elide: Text.ElideRight
                                        text: Logic.clean(modelData.title)
                                        color: root.ink; font.family: root.sans; font.pixelSize: root.px(15); font.weight: Font.DemiBold
                                    }
                                    Text { textFormat: Text.PlainText;
                                        id: rowVersion
                                        visible: text !== ""
                                        text: Logic.versionText(modelData.version)
                                        color: root.ink; font.family: root.sans; font.pixelSize: root.px(15)
                                    }
                                    Repeater {
                                        model: Logic.rowPills(modelData)
                                        Pill { required property var modelData; text: modelData.text; tone: modelData.tone; maxWidth: rowFlow.width }
                                    }
                                }
                                Text { textFormat: Text.PlainText;
                                    text: Logic.rowSubtitle(modelData)
                                    // Narrow: wrapped whole (the kind and entry number came last and were cut).
                                    wrapMode: root.narrow ? Text.WrapAtWordBoundaryOrAnywhere : Text.NoWrap
                                    elide: root.narrow ? Text.ElideNone : Text.ElideRight; Layout.fillWidth: true
                                    color: root.dim; font.family: root.mono; font.pixelSize: root.px(12)
                                }
                            }
                            MouseArea { id: rowArea; anchors.fill: parent; hoverEnabled: true; cursorShape: Qt.PointingHandCursor; onClicked: root.open(modelData) }
                        }
                    }
                    Action { visible: root.next !== "" && !root.loading && (root.unifiedOk || root.query === ""); label: "More"; onPressed: root.loadList(true) }
                    Action { visible: !root.loading && root.problem !== ""; label: "Retry"; onPressed: root.loadList(false) }
                }
            }

            // The entry, or + Add. In one column it takes the whole width, with Back.
            Rectangle {
                visible: !root.narrow || root.paneOpen
                Layout.fillWidth: true
                Layout.fillHeight: true
                radius: 8; color: root.card; border.color: root.line
                Text { textFormat: Text.PlainText;
                    visible: !root.selected && !root.adding
                    anchors.centerIn: parent
                    width: parent.width - 40
                    horizontalAlignment: Text.AlignHCenter
                    wrapMode: Text.Wrap
                    text: "Pick an entry to see what the registry says about it, or + Add one."
                    color: root.dim; font.family: root.sans; font.pixelSize: root.px(14)
                }
                Flickable {
                    id: detailFlick
                    visible: !!root.selected && !root.adding
                    anchors.fill: parent
                    anchors.margins: 14
                    clip: true
                    contentWidth: width
                    contentHeight: detail.implicitHeight
                    flickableDirection: Flickable.VerticalFlick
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
                        readonly property var repoLink: root.resolved && detail.kind === "deployer" && root.resolved.repo_link ? root.resolved.repo_link : root.claim && root.claim.repo_link ? root.claim.repo_link : u ? u.repoLink : null
                        readonly property var repoRow: Logic.repoLinkRow(detail.repoLink)
                        readonly property var trust: Logic.trustListing(u, verdict)

                        Action { visible: root.narrow; label: "‹ Back to the list"; onPressed: root.back() }

                        Flow {
                            id: detailHead
                            Layout.fillWidth: true
                            spacing: 10
                            Text { textFormat: Text.PlainText
                                width: Math.min(implicitWidth, detailHead.width)
                                wrapMode: Text.WrapAnywhere
                                text: detail.u ? Logic.clean(detail.u.title) : ""
                                color: root.ink; font.family: root.sans; font.pixelSize: root.px(22); font.weight: Font.Bold }
                            Text { textFormat: Text.PlainText; visible: text !== ""; text: detail.u ? Logic.versionText(detail.u.version) : ""; color: root.dim; font.family: root.sans; font.pixelSize: root.px(18); height: 30; verticalAlignment: Text.AlignVCenter }
                            Repeater {
                                model: detail.u ? Logic.rowPills(detail.u) : []
                                Pill { required property var modelData; text: modelData.text; tone: modelData.tone; maxWidth: detailHead.width }
                            }
                            Text { textFormat: Text.PlainText;
                                visible: !!(root.label && root.label.verified)
                                text: "✓ verified here"
                                color: root.good; font.family: root.sans; font.pixelSize: root.px(13); font.weight: Font.DemiBold
                            }
                        }
                        NoticeText { at: "detail" }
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

                        // Listed by the apps directory for its developer: three-step claim flow.
                        Rectangle {
                            id: trustCard
                            visible: !!detail.trust
                            Layout.fillWidth: true
                            implicitHeight: trustCol.implicitHeight + 16
                            radius: 6; color: Qt.rgba(root.brass.r, root.brass.g, root.brass.b, 0.10); border.color: root.brass
                            readonly property var lineInfo: detail.trust ? Logic.claimLine(detail.trust.lnsName, root.claimAccount) : ({ ok: false, line: "", bareAccount: "" })
                            readonly property var fileState: detail.trust ? Logic.claimFileStatus(root.claimFileResult, detail.trust.lnsName, root.claimAccount) : ({ found: false, text: "", tone: "dim" })
                            ColumnLayout {
                                id: trustCol
                                anchors.fill: parent; anchors.margins: 8; spacing: 6
                                Text { textFormat: Text.PlainText; Layout.fillWidth: true; wrapMode: Text.Wrap; text: detail.trust ? detail.trust.title : ""
                                       color: root.ink; font.family: root.sans; font.pixelSize: root.px(15); font.weight: Font.DemiBold }
                                Text { textFormat: Text.PlainText; Layout.fillWidth: true; wrapMode: Text.Wrap; text: detail.trust ? detail.trust.text : ""
                                       color: root.ink; font.family: root.sans; font.pixelSize: root.px(13) }
                                Text { textFormat: Text.PlainText; Layout.fillWidth: true; wrapMode: Text.Wrap; text: detail.trust ? detail.trust.step1 : ""
                                       color: root.ink; font.family: root.sans; font.pixelSize: root.px(13); font.weight: Font.DemiBold; Layout.topMargin: 2 }
                                Field {
                                    id: claimAccountField
                                    Layout.fillWidth: true
                                    monospace: true
                                    text: root.claimAccount
                                    placeholder: "Public/… (your account)"
                                    onEdited: { root.claimAccount = text.trim(); root.claimFileResult = null; root.unsay("detail-trust") }
                                }
                                Text { textFormat: Text.PlainText
                                    visible: root.claimAccount !== "" && !Logic.accountText(root.claimAccount)
                                    Layout.fillWidth: true; wrapMode: Text.Wrap
                                    text: "That doesn't look like an account (Public/ followed by about 44 letters and digits)."
                                    color: root.alarm; font.family: root.sans; font.pixelSize: root.px(12)
                                }
                                Text { textFormat: Text.PlainText; Layout.fillWidth: true; wrapMode: Text.Wrap; text: detail.trust ? detail.trust.step2 : ""
                                       color: root.ink; font.family: root.sans; font.pixelSize: root.px(13); font.weight: Font.DemiBold; Layout.topMargin: 2 }
                                Rectangle {
                                    visible: trustCard.lineInfo.line !== ""
                                    Layout.fillWidth: true
                                    implicitHeight: claimLineText.implicitHeight + 12
                                    radius: 6; color: root.slate; border.color: root.line
                                    Text { textFormat: Text.PlainText
                                        id: claimLineText
                                        anchors.fill: parent; anchors.margins: 6
                                        wrapMode: Text.WrapAnywhere
                                        text: trustCard.lineInfo.line
                                        color: root.ink; font.family: root.mono; font.pixelSize: root.px(12)
                                    }
                                }
                                Flow {
                                    Layout.fillWidth: true
                                    spacing: 8
                                    Action { label: "Copy the line"; enabledNow: trustCard.lineInfo.ok; onPressed: root.copyText(trustCard.lineInfo.line, "detail-trust") }
                                    Action { label: root.claimFileBusy ? "Checking…" : "Check my repository"; strong: true; enabledNow: !root.claimFileBusy && !!(detail.trust && detail.trust.lnsName); onPressed: root.checkClaimFile() }
                                }
                                Text { textFormat: Text.PlainText
                                    visible: trustCard.fileState.text !== ""
                                    Layout.fillWidth: true; wrapMode: Text.Wrap
                                    text: trustCard.fileState.text
                                    color: root.toneColor(trustCard.fileState.tone)
                                    font.family: root.sans; font.pixelSize: root.px(13); font.weight: Font.DemiBold
                                }
                                Text { textFormat: Text.PlainText; Layout.fillWidth: true; wrapMode: Text.Wrap; text: detail.trust ? detail.trust.step3 : ""
                                       color: root.ink; font.family: root.sans; font.pixelSize: root.px(13); Layout.topMargin: 2 }
                                Flow {
                                    Layout.fillWidth: true
                                    spacing: 8
                                    Action { label: "Add your own entry"; strong: trustCard.fileState.found; enabledNow: !!(root.config && root.config.registry) && root.unifiedOk; onPressed: root.startAddFromListing(detail.u) }
                                    Action { label: "Want it removed instead?"; onPressed: root.openLink(Logic.CLAIM_ISSUE_URL, "detail-trust") }
                                }
                                Text { textFormat: Text.PlainText; Layout.fillWidth: true; wrapMode: Text.Wrap; text: detail.trust ? detail.trust.note : ""
                                       color: root.dim; font.family: root.sans; font.pixelSize: root.px(12) }
                                NoticeText { at: "detail-trust" }
                            }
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
                                Flow {
                                    id: checkHead
                                    Layout.fillWidth: true
                                    spacing: 8
                                    Text { textFormat: Text.PlainText; text: "Three checks"; color: root.ink; font.family: root.sans; font.pixelSize: root.px(15); font.weight: Font.DemiBold }
                                    Pill { text: checkCard.badge.text; tone: checkCard.badge.tone; maxWidth: checkHead.width }
                                    Text { textFormat: Text.PlainText; text: root.claimBusy ? "checking…" : root.claim ? "checked just now" : "from the list"; color: root.dim; font.family: root.sans; font.pixelSize: root.px(12); height: 22; verticalAlignment: Text.AlignVCenter }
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
                                    GridLayout {
                                        required property var modelData
                                        Layout.fillWidth: true
                                        columns: root.narrow ? 2 : 3
                                        columnSpacing: 8
                                        rowSpacing: 1
                                        Text { textFormat: Text.PlainText; text: modelData.state === "passed" ? "✓" : modelData.state === "failed" ? (modelData.failed ? "✗" : "!") : "·"
                                               color: modelData.state === "passed" ? root.good : modelData.state === "failed" ? root.alarm : root.dim
                                               font.family: root.sans; font.pixelSize: root.px(14); font.weight: Font.Bold; Layout.alignment: Qt.AlignTop }
                                        Text { textFormat: Text.PlainText; text: modelData.label; color: root.ink; font.family: root.sans; font.pixelSize: root.px(13); Layout.alignment: Qt.AlignTop
                                               Layout.preferredWidth: root.narrow ? -1 : 190; Layout.fillWidth: root.narrow; wrapMode: Text.Wrap
                                               font.weight: modelData.failed ? Font.Bold : Font.Normal }
                                        Item { visible: root.narrow; implicitWidth: 1 }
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
                                Field { id: claimLgxField; Layout.fillWidth: true; monospace: true; text: root.claimLgx; placeholder: "downloaded .lgx on this machine (optional: checks the release files)"
                                        onAccepted: { root.claimLgx = text; root.checkNow() } }
                                Flow {
                                    Layout.fillWidth: true
                                    spacing: 8
                                    Action { label: root.claimBusy ? "Checking…" : "Check now"; enabledNow: !root.claimBusy && !!(detail.u && detail.u.lnsName)
                                             onPressed: { root.unsay("detail-check"); root.claimLgx = claimLgxField.text; root.checkNow(true) } }
                                    Action { label: "Copy lns://"; visible: !!(detail.u && detail.u.lnsName); onPressed: root.copyText("lns://" + detail.u.lnsName, "detail-check") }
                                }
                                NoticeText { at: "detail-check" }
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
                            Layout.fillWidth: true; wrapMode: Text.Wrap
                            text: f.text
                            color: f.tone === "good" ? root.good : f.tone === "warn" ? root.brass : root.dim
                            font.family: root.sans; font.pixelSize: root.px(13); font.weight: Font.DemiBold
                        }
                        // The source repository, as a link.
                        LinkRow {
                            readonly property var src: detail.e && detail.e.source ? detail.e.source : null
                            visible: !!src && Logic.linkUrl(src.repo) !== ""
                            key: "Source"
                            url: src ? Logic.linkUrl(src.repo) : ""
                            after: !src ? "" : Logic.isZeroHex(src.commit) ? "No git commit recorded" : src.commit ? "at commit " + Logic.clean(src.commit) : ""
                        }
                        Row2 { key: "Source"; visible: !!(detail.e && detail.e.source) && Logic.linkUrl(detail.e.source.repo) === ""
                               value: detail.e && detail.e.source ? (detail.e.source.repo || "archive on Storage") + (detail.e.source.commit && !Logic.isZeroHex(detail.e.source.commit) ? " @ " + detail.e.source.commit.slice(0, 12) : "") : ""; monospace: true }
                        Row2 {
                            visible: detail.repoRow.show
                            key: "Repository"
                            value: detail.repoRow.text
                            tone: root.toneColor(detail.repoRow.tone)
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
                        Tick { visible: root.remote; Layout.fillWidth: true; alarming: true; checked: root.remoteOk; onToggled: root.remoteOk = !root.remoteOk
                               label: "Changes here spend real funds on " + Logic.clean(root.config ? root.config.sequencer : "") }

                        // Author tools: prepared by the module, signed by your lezreg wallet.
                        Text { textFormat: Text.PlainText; Layout.fillWidth: true; wrapMode: Text.Wrap; text: "If your lezreg wallet is this entry's author"; color: root.ink; font.family: root.sans; font.pixelSize: root.px(15); font.weight: Font.DemiBold; Layout.topMargin: 8 }
                        RowLayout {
                            Layout.fillWidth: true
                            spacing: 8
                            Field { id: versionField; Layout.preferredWidth: root.narrow ? 90 : 120; text: root.editVersion; placeholder: "version" }
                            Field { id: descField; Layout.fillWidth: true; text: root.editDescription; placeholder: "description" }
                        }
                        Flow {
                            Layout.fillWidth: true
                            spacing: 8
                            Action {
                                label: "Update…"
                                enabledNow: !!detail.e && !detail.e.frozen
                                onPressed: root.prepare("prepare_update", { version: versionField.text.trim(), description: descField.text })
                            }
                            Action { label: "Freeze…"; grave: true; enabledNow: !!detail.e && !detail.e.frozen; onPressed: root.prepare("prepare_freeze", {}) }
                        }
                        NoticeText { at: "detail-author" }

                        // The confirm sheet.
                        Rectangle {
                            visible: !!root.change && !root.addSheet
                            Layout.fillWidth: true
                            implicitHeight: sheet.implicitHeight + 20
                            radius: 8; color: Qt.rgba(root.brass.r, root.brass.g, root.brass.b, 0.12); border.color: root.brass
                            readonly property var g: Logic.changeGroups(root.change)
                            ColumnLayout {
                                id: sheet
                                anchors.fill: parent; anchors.margins: 10; spacing: 4
                                Repeater {
                                    model: parent.parent.g.main
                                    Text { textFormat: Text.PlainText; required property var modelData; Layout.fillWidth: true; text: modelData; color: root.ink; wrapMode: Text.Wrap; font.family: root.sans; font.pixelSize: root.px(13) }
                                }
                                Text { textFormat: Text.PlainText; visible: parent.parent.g.details.length > 0; Layout.fillWidth: true; Layout.topMargin: 4; text: "Technical details (also signed)"; color: root.dim; font.family: root.sans; font.pixelSize: root.px(12); font.weight: Font.DemiBold }
                                Repeater {
                                    model: parent.parent.g.details
                                    Text { textFormat: Text.PlainText; required property var modelData; Layout.fillWidth: true; text: modelData; color: root.dim; wrapMode: Text.Wrap; font.family: root.sans; font.pixelSize: root.px(12) }
                                }
                                Flow {
                                    Layout.fillWidth: true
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
                        GridLayout {
                            visible: detail.hasProgram
                            columns: root.narrow ? 1 : 2
                            columnSpacing: 8
                            rowSpacing: 2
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
                    contentWidth: width
                    contentHeight: addCol.implicitHeight
                    flickableDirection: Flickable.VerticalFlick
                    ColumnLayout {
                        id: addCol
                        width: parent.width
                        spacing: 10

                        Action { visible: root.narrow; label: "‹ Back to the list"; onPressed: root.back() }
                        RowLayout {
                            Layout.fillWidth: true
                            Text { textFormat: Text.PlainText; Layout.fillWidth: true; wrapMode: Text.Wrap; text: "Add an app or a program"; color: root.ink; font.family: root.sans; font.pixelSize: root.px(22); font.weight: Font.Bold }
                            Action { visible: !root.narrow; label: "Close"; onPressed: root.back() }
                        }
                        Text { textFormat: Text.PlainText; Layout.fillWidth: true; wrapMode: Text.Wrap; color: root.dim; font.family: root.sans; font.pixelSize: root.px(13)
                               text: "One list: an entry is an app, a program, or both. Fill this in, preview what would be written, then approve once. Your lezreg wallet signs; nothing is sent before you approve." }

                        Labelled {
                            label: "Repository"
                            help: "Its public https:// address. Fill from repository reads metadata.json and lezreg.toml on the default branch."
                            Field { id: repoField; onEdited: { root.formEdited(); root.repoFill = null; root.unsay("add-repo") } Layout.fillWidth: true; monospace: true; text: root.addRepo; placeholder: "https://github.com/owner/repo"
                                    onAccepted: { root.addRepo = text.trim(); root.fillFromRepo() } }
                            Flow {
                                Layout.fillWidth: true
                                spacing: 8
                                Action { label: root.repoBusy ? "Checking…" : "Fill from repository"; enabledNow: !root.repoBusy; onPressed: root.fillFromRepo() }
                                Action { label: "Guess name from URL"; onPressed: root.guessModule() }
                            }
                            NoticeText { at: "add-repo" }
                        }
                        Labelled {
                            label: "Module or program name"
                            help: "The \"name\" in metadata.json or lezreg.toml (for example bosphorus_ui or vest)."
                            Field { id: moduleField; onEdited: { root.formEdited(); if (text.trim() !== root.guessedModule) root.guessHint = "" } Layout.fillWidth: true; monospace: true; text: root.addModule; placeholder: "module_name"; onAccepted: root.addModule = text.trim() }
                            Text { textFormat: Text.PlainText; visible: root.guessHint !== ""; Layout.fillWidth: true; wrapMode: Text.Wrap; text: root.guessHint
                                   color: root.brass; font.family: root.sans; font.pixelSize: root.px(12) }
                        }
                        Labelled {
                            label: "Version (optional)"
                            help: "Filled from lezreg.toml or metadata.json when present."
                            Field { id: addVersionField; onEdited: { root.addVersion = text.trim(); root.formEdited() } Layout.fillWidth: true; monospace: true; text: root.addVersion; placeholder: "1.0.0"; onAccepted: root.addVersion = text.trim() }
                        }
                        Labelled {
                            label: "Description (optional)"
                            help: "Filled from lezreg.toml or metadata.json when present."
                            Field { id: addDescField; onEdited: { root.addDescription = text.trim(); root.formEdited() } Layout.fillWidth: true; text: root.addDescription; placeholder: "Short description of the app or program"; onAccepted: root.addDescription = text.trim() }
                        }
                        Labelled {
                            label: "Your account"
                            help: "The account your lezreg wallet signs with: it publishes the entry and pays its fee."
                            Field { id: accountField; onEdited: { root.myAccount = text.trim(); root.formEdited() } Layout.fillWidth: true; monospace: true; text: root.myAccount; placeholder: "your account id (Public/…)"; onAccepted: root.myAccount = text.trim() }
                            Text { textFormat: Text.PlainText; Layout.fillWidth: true; wrapMode: Text.Wrap; text: Logic.ACCOUNT_HELP; color: root.dim; font.family: root.sans; font.pixelSize: root.px(12) }
                            Flow {
                                Layout.fillWidth: true
                                spacing: 8
                                Action { label: "How to install lezreg"; onPressed: root.openLink(Logic.INSTALL_URL, "add-account") }
                                Action { label: "Wallet commands"; onPressed: root.openLink(Logic.WALLET_URL, "add-account") }
                            }
                            NoticeText { at: "add-account" }
                        }
                        Labelled {
                            label: "LEZ program id (optional)"
                            help: "Leave it empty for an app with no LEZ program of its own. Filled from [deploy] program in lezreg.toml when present."
                            Field { id: programField; onEdited: { root.addProgram = text.trim(); root.formEdited() } Layout.fillWidth: true; monospace: true; text: root.addProgram; placeholder: "program id, or empty"; onAccepted: root.addProgram = text.trim() }
                            Tick { visible: programField.text.trim() !== ""; Layout.fillWidth: true; checked: root.addDeployer; onToggled: root.addDeployer = !root.addDeployer
                                   label: "My wallet holds this program's header key (a deployer entry). Otherwise it is a community entry, written by you about the program." }
                        }
                        // Repository link note for program entries: exact line to commit under [deploy].
                        Rectangle {
                            readonly property var note: Logic.repoLinkNote(root.repoFill, root.myAccount, root.addProgram)
                            visible: note.show
                            Layout.fillWidth: true
                            implicitHeight: linkNoteCol.implicitHeight + 16
                            radius: 6
                            color: note.linked ? Qt.rgba(root.good.r, root.good.g, root.good.b, 0.10) : Qt.rgba(root.brass.r, root.brass.g, root.brass.b, 0.10)
                            border.color: note.linked ? root.good : root.brass
                            ColumnLayout {
                                id: linkNoteCol
                                anchors.fill: parent; anchors.margins: 8; spacing: 6
                                Text { textFormat: Text.PlainText; Layout.fillWidth: true; wrapMode: Text.Wrap; text: parent.parent.note.text; color: root.ink; font.family: root.sans; font.pixelSize: root.px(13) }
                                Action { visible: parent.parent.note.copyText !== ""; label: "Copy author line"; onPressed: root.copyText(parent.parent.note.copyText, "add-link") }
                                NoticeText { at: "add-link" }
                            }
                        }
                        Labelled {
                            label: "Release package (optional)"
                            help: "A downloaded .lgx (or unpacked package folder) on this machine: its version, files, hashes and platforms go into the entry."
                            Field { id: lgxField; onEdited: root.formEdited(); Layout.fillWidth: true; monospace: true; text: root.addLgx; placeholder: "/path/to/module-1.0.0.lgx"; onAccepted: root.addLgx = text.trim() }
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
                                       label: "Name it: the project's LNS name (lns://<name>) is its publisher, and the entry's author label says so. Unticked, the entry names no publisher." }
                                // Narrow: Check name under the field, so the name is readable (0.3.3: ~100 px at 390).
                                GridLayout {
                                    visible: root.addUseName
                                    Layout.fillWidth: true
                                    columns: root.narrow ? 1 : 2
                                    columnSpacing: 8
                                    rowSpacing: 6
                                    Field { id: nameField; onEdited: { root.formEdited(); root.nameCheck = null; root.unsay("add-name") } Layout.fillWidth: true; monospace: true; text: root.addName; placeholder: "alice"; onAccepted: { root.addName = text.trim(); root.checkName() } }
                                    Action { label: root.nameBusy ? "Checking…" : "Check name"; enabledNow: !root.nameBusy
                                             onPressed: { root.addName = nameField.text.trim(); root.addModule = moduleField.text.trim(); root.addRepo = repoField.text.trim(); root.checkName() } }
                                }
                                Text { textFormat: Text.PlainText; visible: root.addUseName && !!root.nameState; Layout.fillWidth: true; wrapMode: Text.Wrap
                                       text: root.nameState ? root.nameState.text : ""
                                       color: root.nameState && root.nameState.usable ? root.ink : root.brass; font.family: root.sans; font.pixelSize: root.px(13) }
                                // Not registered: hand the exact name to the Names Wallet.
                                Flow {
                                    visible: root.addUseName && !!root.nameState && root.nameState.state === "available"
                                    Layout.fillWidth: true
                                    spacing: 8
                                    Action { label: "Copy “" + Logic.lnsNameText(root.addName) + "”"; onPressed: root.copyText(Logic.lnsNameText(root.addName), "add-name") }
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
                                NoticeText { at: "add-name" }
                            }
                        }

                        // Spending on a sequencer that is not on this machine needs an explicit yes.
                        Tick { visible: root.remote; Layout.fillWidth: true; alarming: true; checked: root.remoteOk; onToggled: root.remoteOk = !root.remoteOk
                               label: "This entry spends real funds on " + Logic.clean(root.config ? root.config.sequencer : "") }

                        RowLayout {
                            Layout.fillWidth: true
                            spacing: 8
                            Action {
                                label: root.planBusy ? "Preparing…" : "Preview"
                                strong: !root.plan
                                enabledNow: !root.planBusy
                                onPressed: root.previewPressed()
                            }
                            Text { textFormat: Text.PlainText; text: "Nothing is sent: the module builds the entry and shows you what it would write and cost."; color: root.dim; font.family: root.sans; font.pixelSize: root.px(12); Layout.fillWidth: true; wrapMode: Text.Wrap }
                        }
                        NoticeText { at: "add-preview" }

                        // The plan: what would be written, and the stub site at lns://<name>.
                        Rectangle {
                            visible: !!root.plan
                            Layout.fillWidth: true
                            implicitHeight: planCol.implicitHeight + 16
                            radius: 6; color: root.slate; border.color: root.line
                            readonly property var view: Logic.planView(root.plan)
                            ColumnLayout {
                                id: planCol
                                anchors.fill: parent; anchors.margins: 8; spacing: 4
                                Text { textFormat: Text.PlainText; Layout.fillWidth: true; wrapMode: Text.Wrap; text: "What would be written"; color: root.ink; font.family: root.sans; font.pixelSize: root.px(15); font.weight: Font.DemiBold }
                                Repeater {
                                    model: parent.parent.view.main
                                    Text { textFormat: Text.PlainText; required property var modelData; Layout.fillWidth: true; wrapMode: Text.WrapAtWordBoundaryOrAnywhere; text: modelData; color: root.ink; font.family: root.sans; font.pixelSize: root.px(13) }
                                }
                                Text { textFormat: Text.PlainText; Layout.topMargin: 4; visible: parent.parent.view.details.length > 0; Layout.fillWidth: true; text: "Details"; color: root.dim; font.family: root.sans; font.pixelSize: root.px(12); font.weight: Font.DemiBold }
                                Repeater {
                                    model: parent.parent.view.details
                                    Text { textFormat: Text.PlainText; required property var modelData; Layout.fillWidth: true; wrapMode: Text.Wrap; text: modelData; color: root.dim; font.family: root.sans; font.pixelSize: root.px(12) }
                                }
                                Text { textFormat: Text.PlainText; Layout.topMargin: 6; visible: !!(root.plan && root.plan.stub_preview); text: "Stub site"; color: root.ink; font.family: root.sans; font.pixelSize: root.px(14); font.weight: Font.DemiBold }
                                Text { textFormat: Text.PlainText; visible: !!(root.plan && root.plan.stub_preview); Layout.fillWidth: true; wrapMode: Text.WrapAtWordBoundaryOrAnywhere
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
                            readonly property var g: Logic.changeGroups(root.addSheet ? root.change : null)
                            ColumnLayout {
                                id: addSheetCol
                                anchors.fill: parent; anchors.margins: 10; spacing: 4
                                Repeater {
                                    model: parent.parent.g.main
                                    Text { textFormat: Text.PlainText; required property var modelData; Layout.fillWidth: true; text: modelData; color: root.ink; wrapMode: Text.WrapAtWordBoundaryOrAnywhere; font.family: root.sans; font.pixelSize: root.px(13) }
                                }
                                Text { textFormat: Text.PlainText; visible: parent.parent.g.details.length > 0; Layout.fillWidth: true; Layout.topMargin: 4; text: "Technical details (also signed)"; color: root.dim; font.family: root.sans; font.pixelSize: root.px(12); font.weight: Font.DemiBold }
                                Repeater {
                                    model: parent.parent.g.details
                                    Text { textFormat: Text.PlainText; required property var modelData; Layout.fillWidth: true; text: modelData; color: root.dim; wrapMode: Text.Wrap; font.family: root.sans; font.pixelSize: root.px(12) }
                                }
                                Flow {
                                    Layout.fillWidth: true
                                    spacing: 8
                                    Action { label: "Approve and sign"; enabledNow: root.armed; strong: true; onPressed: root.confirmPlan() }
                                    Action { label: "Cancel"; onPressed: { root.change = null; root.addSheet = false } }
                                }
                            }
                        }
                        NoticeText { at: "add-sheet" }
                        Text { textFormat: Text.PlainText;
                            visible: !!root.job
                            Layout.fillWidth: true
                            text: Logic.jobText(root.job)
                            color: root.job && root.job.state === "failed" ? root.alarm : root.job && root.job.state === "applied" ? root.good : root.dim
                            wrapMode: Text.Wrap; font.family: root.sans; font.pixelSize: root.px(13)
                        }
                        ColumnLayout {
                            visible: root.uploadedLine !== ""
                            Layout.fillWidth: true
                            spacing: 4
                            Text { textFormat: Text.PlainText; Layout.fillWidth: true; wrapMode: Text.Wrap; text: root.uploadedLine
                                   color: root.dim; font.family: root.sans; font.pixelSize: root.px(12) }
                            Action { label: "Copy"; onPressed: root.copyText(root.uploadedLine, "add-sheet") }
                        }
                    }
                }
            }
        }
    }
}
