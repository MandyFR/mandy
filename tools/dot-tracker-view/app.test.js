import test from "node:test";
import assert from "node:assert/strict";
import {
  SYNTHETIC_RECORDS, SORT_KEYS, buildGroups, createInitialState, escapeHtml, formatRunLength,
  importDataset, nextSort, normalizeRecord, parseDataset, renderApp, renderGroup, sortGroupRecords,
  toggleGroupSort
} from "./app.js";

// Test-only fixtures. Every name, version and number here is invented, not a benchmark.
const clone = (value) => structuredClone(value);
function run(port, overrides = {}) {
  return {
    port, version: "v1", date: "2030-01-01", source: "https://example.invalid/unit/fixture",
    machine: { gpu: "Test GPU A", cpu: "Test CPU A", ram: 16, driver: "1.2.3-test" },
    setting: { output: "1440p test", upscaler: "TestUpscale", upscaler_mode: "Quality test", rt: "off-test", frame_generation: "off-test" },
    scene: "Test scene A", run_length: 600, crashed: false,
    ...overrides
  };
}
const withMachine = (record, patch) => ({ ...record, machine: { ...record.machine, ...patch } });
const withSetting = (record, patch) => ({ ...record, setting: { ...record.setting, ...patch } });
const recordsOf = (...raws) => raws.map((raw, index) => normalizeRecord(raw, index));
const groupsOf = (...raws) => buildGroups(recordsOf(...raws));
const portsIn = (group) => group.records.map((record) => record.port.text);
const statusOf = (group) => Object.fromEntries(group.records.map((record) => [record.port.text, record.status]));

test("the bundled sample is explicitly synthetic and splits machines, scenes and settings", () => {
  assert.ok(SYNTHETIC_RECORDS.every((record) => /fictional/.test(JSON.stringify({ machine: record.machine, setting: record.setting, scene: record.scene })) && (record.source.startsWith('https://example.invalid/dot/sample/') || record.source.startsWith('bridge:100000000'))));
  const state = createInitialState();
  const groups = buildGroups(state.records, state.sorts);
  assert.equal(state.synthetic, true);
  assert.equal(groups.length, 3);
  assert.deepEqual(groups.map((group) => [group.scene.text, portsIn(group)]), [
    ["Fictional harbour loop", ["amber-port", "cedar-port", "zephyr-port"]],
    ["Fictional ridge road", ["bravo-port", "delta-port"]],
    ["Fictional harbour loop", ["alpha-port"]]
  ]);
  assert.equal(groups[0].machine.gpu.text, "Aster X1 (fictional)");
  assert.equal(groups[2].setting.rt.text, "On (fictional)");
  assert.equal(groups[0].machine.ram.number, 32);
  assert.match(renderApp(state), /32 GB/);
  const html = renderApp(state);
  assert.match(html, /Synthetic sample data\./);
  assert.match(html, /not measurements of real hardware or software/);
  assert.equal((html.match(/<section class="group"/g) || []).length, 3);
  assert.equal((html.match(/<tr class="run/g) || []).length, 6);
  assert.match(html, /Crashed — run cut short/);
  assert.match(html, /run--crashed/);
  assert.match(html, /412 s/);
});

test("changing any one criterion field makes a new group; all else equal stays together", () => {
  const base = run("shared-port");
  for (const groupName of ["machine", "setting"]) {
    for (const field of Object.keys(base[groupName])) {
      const changed = { ...base, [groupName]: { ...base[groupName], [field]: `${base[groupName][field]} — variant` } };
      const groups = groupsOf(base, changed);
      assert.equal(groups.length, 2, `${groupName}.${field} must not be conflated`);
      assert.equal(groups.reduce((total, group) => total + group.records.length, 0), 2);
    }
  }
  assert.equal(groupsOf(clone(base), base).length, 1);
  assert.equal(groupsOf(base, clone(base), { ...base, scene: "Test scene B" }).length, 2);
  assert.equal(groupsOf(base, { ...base, port: "other-port", run_length: 20 }).length, 1);
});

test("two machines running different scenes show two separate tables", () => {
  const machineA = run("a-machine-a-scene", { scene: "Scene A", run_length: 30 });
  const machineB = withMachine(run("z-machine-b-scene", { scene: "Scene B", crashed: true }), { gpu: "Test GPU B" });
  const state = { ...createInitialState(), synthetic: false, records: recordsOf(machineA, machineB) };
  const groups = buildGroups(state.records, state.sorts);
  assert.equal(groups.length, 2);
  assert.notEqual(groups[0].id, groups[1].id);
  assert.deepEqual(groups.map((group) => [group.scene.text, group.machine.gpu.text, portsIn(group)]), [
    ["Scene A", "Test GPU A", ["a-machine-a-scene"]],
    ["Scene B", "Test GPU B", ["z-machine-b-scene"]]
  ]);
  const html = renderApp(state);
  assert.equal((html.match(/<section class="group"/g) || []).length, 2);
  assert.ok(html.indexOf("Scene A") < html.indexOf("Scene B"));
  assert.equal((html.match(/run--crashed/g) || []).length, 1);
  assert.match(html, /Scene B<\/h2>/);
});

test("unsafe delimiters, casing, whitespace and numeric RAM stay distinct or normalize safely", () => {
  const tricky = (gpu, driver) => withMachine(run("p"), { gpu, driver });
  assert.equal(groupsOf(tricky("A|B", "C"), tricky("A", "B|C")).length, 2);
  assert.equal(groupsOf(tricky("A\u001fB", "C"), tricky("A", "B\u001fC")).length, 2);
  assert.equal(groupsOf(tricky("A", "B"), tricky('["A","B"]', "")).length, 2);
  assert.equal(groupsOf(tricky("A", "B"), tricky(" A ", " B ")).length, 1, "only outer whitespace is trimmed");
  assert.equal(groupsOf(tricky("A", "B"), tricky("a", "b")).length, 2, "casing is significant");
  assert.equal(groupsOf(tricky("A  B", "C"), tricky("A B", "C")).length, 2, "inner spacing is significant");
  const numeric = withMachine(run("p"), { ram: 16 });
  const sameNumber = withMachine(run("p"), { ram: 16.0 });
  const moreMemory = withMachine(run("p"), { ram: 32 });
  assert.equal(groupsOf(numeric, sameNumber).length, 1, "16 and 16.0 are the same numeric RAM");
  assert.equal(normalizeRecord(numeric, 0).criteriaKey, normalizeRecord(sameNumber, 99).criteriaKey, "object key order and row id do not matter");
  assert.equal(normalizeRecord(numeric, 0).machine.ram.number, 16);
  assert.equal(normalizeRecord(moreMemory, 0).machine.ram.number, 32);
  assert.equal(normalizeRecord(numeric, 0).machine.ram.text, "16 GB");
  assert.notEqual(normalizeRecord(numeric, 0).criteriaKey, normalizeRecord(moreMemory, 1).criteriaKey);
  const ordered = normalizeRecord(run("p", { machine: { driver: "1.2.3-test", ram: 16, cpu: "Test CPU A", gpu: "Test GPU A" } }), 0);
  for (const [badRam, expected] of [["32", "must be a number of GB"], [0.99, "between 1 and 4096"], [4096.5, "between 1 and 4096"], [NaN, "is not finite"], [null, "is missing"], [true, "must be a number of GB"]]) {
    const rejected = normalizeRecord(withMachine(numeric, { ram: badRam }), 0);
    assert.equal(rejected.machine.ram.known, false, String(badRam));
    assert.equal(rejected.complete, false, String(badRam));
    assert.match(rejected.warnings[0].message, new RegExp(expected));
  }
  for (const [goodRam, shown] of [[1, "1 GB"], [1.5, "1.5 GB"], [4096, "4096 GB"]]) {
    const accepted = normalizeRecord(withMachine(numeric, { ram: goodRam }), 0);
    assert.equal(accepted.machine.ram.known, true);
    assert.equal(accepted.machine.ram.number, goodRam);
    assert.equal(accepted.machine.ram.text, shown);
  }
  assert.equal(ordered.criteriaKey, normalizeRecord(run("p"), 99).criteriaKey, "object key order and row id do not matter");
});

test("incomplete criteria are shown as Unknown and each incomplete run gets its own table", () => {
  const real = run("real");
  const missing = clone(real); delete missing.machine.driver;
  const empty = clone(real); empty.machine.driver = "   ";
  const missingOther = clone(real); delete missingOther.machine.cpu;
  const missingBoth = clone(real); delete missingBoth.machine.driver; delete missingBoth.machine.cpu;
  const groups = groupsOf(real, missing, empty, missingOther, missingBoth);
  assert.equal(groups.length, 5, "the complete run plus four incomplete runs, each isolated");
  assert.deepEqual(groups.map((group) => group.records.length), [1, 1, 1, 1, 1]);
  assert.deepEqual(groups.map((group) => group.complete), [true, false, false, false, false]);
  assert.equal(groups.filter((group) => !group.machine.driver.known).length, 3, "missing driver, blank driver, and both missing");
  assert.equal(groups.filter((group) => !group.machine.cpu.known).length, 2, "missing cpu and both missing");
  assert.equal(normalizeRecord(missing, 1).machine.driver.text, "Unknown");
  const noScene = clone(real); noScene.scene = null;
  const blankScene = clone(real); blankScene.scene = "";
  assert.equal(groupsOf(noScene, blankScene).length, 2, "two runs with unknown scenes are never assumed to match");
  assert.equal(groupsOf(noScene, { ...real, scene: "test scene a" }).length, 2, "Unknown is not a real scene");
  assert.equal(groupsOf(noScene, clone(noScene)).length, 2, "even identical Unknown rows stay apart");
  const noMachine = run("x"); delete noMachine.machine;
  const blankMachine = withMachine(run("x"), { gpu: null, cpu: "", ram: undefined, driver: "  " });
  assert.equal(groupsOf(noMachine, blankMachine).length, 2, "two unknown identities on distinct rows never merge");
  const booleanDriver = withMachine(run("x"), { gpu: null, cpu: "", ram: undefined, driver: false });
  const wrongTypes = normalizeRecord(booleanDriver, 0);
  assert.equal(wrongTypes.machine.driver.text, "Unknown");
  assert.equal(wrongTypes.machine.driver.known, false);
  assert.equal(wrongTypes.warnings.length, 4, "GPU, CPU, RAM, and wrongly typed driver are all Unknown");
  assert.ok(wrongTypes.warnings.some((warning) => warning.field === "machine.driver" && /must be a nonblank string/.test(warning.message)));
  assert.equal(groupsOf(real, withMachine(real, { driver: false })).length, 2, "boolean driver is not coerced into text");
  const wrongGpu = normalizeRecord(withMachine(real, { gpu: 7 }), 0);
  const wrongCpu = normalizeRecord(withMachine(real, { cpu: false }), 0);
  const wrongDriver = normalizeRecord(withMachine(real, { driver: 1.2 }), 0);
  assert.deepEqual([wrongGpu.machine.gpu, wrongCpu.machine.cpu, wrongDriver.machine.driver], [wrongGpu.machine.gpu, wrongCpu.machine.cpu, wrongDriver.machine.driver].map(() => ({ known: false, type: "unknown", text: "Unknown", token: null })), "number/boolean criteria never coerce into known values");
  assert.equal(buildGroups([wrongGpu, wrongCpu, wrongDriver], {}).length, 3, "each wrong-typed run is isolated");
  assert.equal(normalizeRecord(noMachine, 0).warnings[0].field, "machine");
  assert.equal(groupsOf(real, withMachine(real, { ram: " 16 GB test " })).length, 2, "RAM must be numeric; a descriptive string is Unknown");
  assert.equal(normalizeRecord(withMachine(real, { ram: "16" }), 0).machine.ram.text, "Unknown");
  assert.match(normalizeRecord(withMachine(real, { ram: "16" }), 0).warnings[0].message, /must be a number of GB/);
  assert.match(renderApp({ ...createInitialState(), records: recordsOf(withMachine(real, { ram: "16" })) }), /Unknown/);
  const incompleteHtml = renderApp({ ...createInitialState(), records: groupsOf(noMachine, noScene)[1].records });
  assert.match(incompleteHtml, /incomplete criteria/);
  assert.match(incompleteHtml, /At least one criterion is Unknown\. This run cannot be matched to another, so it has its own table\./);
  assert.match(incompleteHtml, /Unknown/);
  const [withoutMachine, withoutScene] = buildGroups(recordsOf(noMachine, noScene), {});
  assert.equal(withoutMachine.records[0].rowId, 0);
  assert.equal(withoutScene.records[0].rowId, 1, "group membership is per run, not a shared Unknown bucket");
});

test("default order is alphabetical Port within each group, with deterministic tie-breakers", () => {
  const raws = [
    run("zulu"), run("Alpha", { run_length: 2 }), run("bravo", { version: "v2" }),
    run("alpha", { version: "v1" }), run("Alpha", { version: "v-1", date: "1999" }),
    run("charlie", { run_length: 1 }), run("Delta", { run_length: 9 })
  ];
  const records = recordsOf(...raws);
  const [group] = buildGroups(records, {});
  assert.deepEqual(group.sort, { key: "port", direction: "asc" });
  assert.deepEqual(portsIn(group), ["Alpha", "Alpha", "alpha", "bravo", "charlie", "Delta", "zulu"]);
  assert.deepEqual(group.records.slice(0, 3).map((record) => record.version.text), ["v-1", "v1", "v1"]);
  assert.deepEqual(group.records.slice(0, 3).map((record) => record.rowId), [4, 1, 3], "equal port/version keeps load order");
  assert.deepEqual(buildGroups([...records].reverse(), {}).map(portsIn), [["Alpha", "Alpha", "alpha", "bravo", "charlie", "Delta", "zulu"]]);
  // Ports are compared as text; malformed run lengths never masquerade as zero.
  assert.deepEqual(portsIn(groupsOf(run("10"), run("2"), run("1"))[0]), ["1", "10", "2"], "pure alphabetical, not numeric ordering");
});

test("each run length is numeric with a clear seconds unit; formatting does not round", () => {
  assert.equal(formatRunLength(0), "0 s");
  assert.equal(formatRunLength(90), "90 s");
  assert.equal(formatRunLength(1830), "1830 s");
  assert.equal(formatRunLength(12.5), "12.5 s");
  assert.equal(formatRunLength(null), "Unknown");
  for (const bad of ["600", 0, -1, 86400.0001, NaN, Infinity, null, undefined, true]) {
    const record = normalizeRecord(run("p", { run_length: bad }), 0);
    assert.equal(record.runLength, null);
    assert.ok(record.warnings.some((warning) => warning.field === "run_length" && /shown as Unknown/.test(warning.message)), String(bad));
  }
  for (const good of [0.001, 86400]) {
    assert.equal(normalizeRecord(run("p", { run_length: good }), 0).runLength, good);
    assert.equal(normalizeRecord(run("p", { run_length: good }), 0).warnings.length, 0);
  }
  assert.equal(normalizeRecord(run("p", { run_length: 1e-9 }), 0).warnings.length, 0, "the bound is strictly > 0; display may round tiny values");
  const html = renderGroup(groupsOf(run("long", { run_length: 1830 }))[0]);
  assert.match(html, /<td class="num">1830 s<\/td>/);
});

test("crash status is explicit in words, icon, class, and aria-sort-independent table markup", () => {
  const good = run("done", { crashed: false, run_length: 700 });
  const short = run("cut-short", { crashed: true, run_length: 42 });
  const noFlag = run("no-flag"); delete noFlag.crashed;
  const wrongFlag = run("wrong-flag", { crashed: "yes" });
  const records = importDataset(createInitialState(), JSON.stringify([good, short, noFlag, wrongFlag]), "status-cases.json").state.records;
  assert.deepEqual(records.map((record) => record.status), ["completed", "crashed", "unknown", "unknown"]);
  const html = renderGroup(buildGroups(records)[0]);
  assert.equal((html.match(/run--crashed/g) || []).length, 1);
  assert.match(html, /<tr class="run run--crashed" data-row-id="1"><th scope="row">cut-short<\/th>.*?⚠<\/span>Crashed — run cut short<\/span><\/td>/);
  assert.match(html, /<td class="num">42 s<\/td>/);
  assert.equal((html.match(/>✓<\/span>Completed</g) || []).length, 1);
  assert.equal((html.match(/>\?<\/span>Unknown — crash flag not reported</g) || []).length, 2);
  assert.match(html, /badge--crashed/);
  assert.match(html, /badge--unknown/);
  assert.ok(!/crashed" type="checkbox"/.test(html));
});

test("nextSort toggles the same heading and resets to ascending on a new heading", () => {
  assert.deepEqual(nextSort(undefined, "port"), { key: "port", direction: "desc" }, "default is already ascending by port");
  assert.deepEqual(nextSort(undefined, "version"), { key: "version", direction: "asc" });
  assert.deepEqual(nextSort({ key: "port", direction: "asc" }, "port"), { key: "port", direction: "desc" });
  assert.deepEqual(nextSort({ key: "port", direction: "asc" }, "runLength"), { key: "runLength", direction: "asc" });
  assert.deepEqual(nextSort({ key: "runLength", direction: "desc" }, "version"), { key: "version", direction: "asc" });
  assert.deepEqual(nextSort({ key: "version", direction: "asc" }, "port"), { key: "port", direction: "asc" });
  assert.throws(() => nextSort(undefined, "gpu"), /Unknown sort column/);
  assert.deepEqual(SORT_KEYS, ["port", "version", "runLength", "status"]);
});

test("sorting one group never reorders another table and there is no overall rank", () => {
  const raws = [
    run("echo", { run_length: 30 }), run("alpha", { run_length: 100 }),
    withMachine(run("golf", { run_length: 200 }), { gpu: "Test GPU B" }),
    withMachine(run("foxtrot", { run_length: 10 }), { gpu: "Test GPU B" }),
    withSetting(run("hotel", { run_length: 500 }), { rt: "on-test" }),
    run("bravo", { run_length: 50 })
  ];
  let state = { ...createInitialState(), synthetic: false, records: recordsOf(...raws) };
  const before = buildGroups(state.records, state.sorts);
  assert.equal(before.length, 3);
  assert.deepEqual(before.map((group) => portsIn(group)), [["alpha", "bravo", "echo"], ["foxtrot", "golf"], ["hotel"]]);
  const untouched = before.slice(1);

  state = toggleGroupSort(state, "group-0", "runLength");
  assert.deepEqual(state.sorts, { "group-0": { key: "runLength", direction: "asc" } });
  let after = buildGroups(state.records, state.sorts);
  assert.deepEqual(portsIn(after[0]), ["echo", "bravo", "alpha"]);
  assert.deepEqual(after.slice(1), untouched);
  assert.equal(after[0].records[0].rowId, 0, "originating table stays identifiable; no rank stored on records");
  assert.ok(!("rank" in after[0].records[0]));

  state = toggleGroupSort(state, "group-0", "runLength");
  after = buildGroups(state.records, state.sorts);
  assert.deepEqual(portsIn(after[0]), ["alpha", "bravo", "echo"]);
  assert.deepEqual(after.slice(1), untouched);

  state = toggleGroupSort(state, "group-1", "port");
  after = buildGroups(state.records, state.sorts);
  assert.deepEqual(portsIn(after[1]), ["golf", "foxtrot"]);
  assert.deepEqual(portsIn(after[0]), ["alpha", "bravo", "echo"], "group 0 remains alphabetically ordered");
  assert.deepEqual(after[2], untouched[1]);
  assert.equal(after[1].records[0].rowId, 2, "row id is origin, not rank");
  assert.deepEqual(Object.keys(state.sorts).sort(), ["group-0", "group-1"]);
  assert.throws(() => toggleGroupSort(state, "", "port"), /non-empty/);
});

test("numeric, status and text sorts apply only within their group; ties and missing values are deterministic", () => {
  const raws = [
    run("b", { run_length: 90, version: "v2", crashed: false }),
    run("a", { run_length: 100, version: "v10", crashed: true }),
    run("c", { run_length: 90, version: "v1", crashed: false }),
    run("unknown-length", { run_length: null, version: "v3" }),
    run("d", { run_length: 2, version: "v1" })
  ];
  delete raws[3].crashed;
  const records = importDataset(createInitialState(), JSON.stringify(raws), "sort-cases.json").state.records;
  const [group] = buildGroups(records, {});
  assert.deepEqual(sortGroupRecords(group.records, { key: "runLength", direction: "asc" }).map((record) => record.port.text),
    ["d", "b", "c", "a", "unknown-length"], "90 s is numeric 90, not text before 2; equal lengths tie on port");
  assert.deepEqual(sortGroupRecords(group.records, { key: "runLength", direction: "desc" }).map((record) => record.port.text),
    ["a", "b", "c", "d", "unknown-length"], "missing lengths stay last, equal lengths retain ascending port tie-break");
  assert.deepEqual(sortGroupRecords(group.records, { key: "status", direction: "asc" }).map((record) => record.port.text),
    ["b", "c", "d", "a", "unknown-length"]);
  assert.deepEqual(sortGroupRecords(group.records, { key: "status", direction: "desc" }).map((record) => record.port.text),
    ["a", "b", "c", "d", "unknown-length"]);
  assert.deepEqual(sortGroupRecords(group.records, { key: "version", direction: "asc" }).map((record) => record.port.text),
    ["c", "d", "a", "b", "unknown-length"], "alphabetical version order v1, v1, v10, v2, v3, with port as tie-break");
  assert.deepEqual(sortGroupRecords(group.records, { key: "version", direction: "desc" }).map((record) => record.port.text),
    ["unknown-length", "b", "a", "c", "d"], "ties always break ascending, even in descending order");
  assert.deepEqual(group.records.map((record) => record.port.text), ["a", "b", "c", "d", "unknown-length"], "sortGroupRecords does not mutate input");
});

test("sorting markup is scoped per group and exposes the active direction", () => {
  const state0 = { ...createInitialState(), synthetic: false, records: recordsOf(run("b", { run_length: 600 }), run("a", { run_length: 600 }), withMachine(run("z"), { gpu: "Test GPU B" })) };
  const state1 = toggleGroupSort(state0, "group-0", "port");
  const html = renderApp(state1);
  const tables = html.split('<section class="group"').slice(1);
  assert.equal(tables.length, 2);
  assert.match(tables[0], /aria-sort="descending"><button[^>]*data-sort-group="group-0" data-sort-key="port"[^>]*aria-label="Port: sort this table only, ascending order"/);
  assert.match(tables[0], /aria-sort="none"><button[^>]*data-sort-group="group-0" data-sort-key="runLength"/);
  assert.equal((tables[0].match(/aria-sort="descending"/g) || []).length, 1);
  assert.match(tables[1], /data-sort-group="group-1"/);
  assert.equal((tables[1].match(/aria-sort="none"/g) || []).length, 3);
  assert.equal((tables[1].match(/aria-sort=/g) || []).length, 4, "four sortable columns, none active in group 1");
  assert.ok(tables[0].indexOf(">b<") < tables[0].indexOf(">a<"));
  assert.ok(tables[1].indexOf(">z<") > 0);
  assert.doesNotMatch(html, /overall|leaderboard|<h[12][^>]*>.*rank/i);
  assert.match(tables[0], /data-row-id="1"/);
  assert.match(tables[0], />2 runs in this table</);
});

test("escaped output keeps hostile strings out of attributes, elements, and scripts", () => {
  assert.equal(escapeHtml(`&<>"'`), "&amp;&lt;&gt;&quot;&#39;");
  const probe = `"><img src=x onerror=alert(1)><script>alert('x')</script>&`;
  const raw = withMachine(run(probe, { version: "<b>v</b>", source: "[link](javascript:alert(1))", date: "&copy;", run_length: 12.5 }), { gpu: probe.replace("img", "svg") });
  raw.scene = probe; raw.setting = Object.fromEntries(Object.keys(raw.setting).map((key) => [key, probe]));
  raw.machine.ram = probe;
  const record = normalizeRecord(raw, 0);
  assert.equal(record.machine.ram.known, false, "hostile RAM text is not coerced");
  assert.equal(record.warnings[0].field, "machine.ram");
  const html = renderGroup(buildGroups([record])[0]);
  assert.doesNotMatch(html, /<script>|<img|<svg|href="javascript/i);
  assert.ok(!html.includes(probe));
  assert.ok(html.includes("&lt;script&gt;alert(&#39;x&#39;)&lt;/script&gt;"));
  assert.ok(html.includes("&quot;&gt;&lt;img src=x onerror=alert(1)&gt;"));
  const rendered = renderApp({ ...createInitialState(), synthetic: false, records: [record], files: ["<img src=x onerror=alert(2)>.json"] });
  assert.ok(!rendered.includes("<img src=x"));
  assert.ok(rendered.includes("&lt;img src=x onerror=alert(2)&gt;.json"));
  const note = renderApp({ ...createInitialState(), records: [record], issues: ['<img src=x onerror="bad()">'] });
  assert.doesNotMatch(note, /<img src=x/);
});

test("parser accepts a canonical JSON array or {measurements}; rejects malformed, legacy and empty input", () => {
  const one = run("p");
  assert.deepEqual(parseDataset(JSON.stringify([one])), [one]);
  assert.deepEqual(parseDataset(JSON.stringify({ measurements: [one], ignoredMetadata: true })), [one]);
  assert.deepEqual(parseDataset("\uFEFF" + JSON.stringify({ measurements: [one], ignoredMetadata: true })), [one]);
  assert.throws(() => parseDataset("{broken"), /not valid JSON/);
  assert.throws(() => parseDataset("null"), /JSON array of runs/);
  assert.throws(() => parseDataset('{"runs":[]}'), /"measurements" array/);
  assert.throws(() => parseDataset("[]"), /contains no runs/);
  assert.throws(() => parseDataset('{"measurements":{}}'), /"measurements" array/);
  assert.throws(() => parseDataset(JSON.stringify({ records: [one] })), /"measurements" array/, "legacy wrapper name is not accepted");
  assert.throws(() => parseDataset(null), /must be a string/);
  assert.throws(() => normalizeRecord([], 0), /must be a JSON object/);
});

test("a first real upload replaces the synthetic sample; later uploads append as separate tables", () => {
  const initial = createInitialState();
  const snapshot = JSON.stringify(initial);
  const machineB = withMachine(run("b-port", { scene: "Scene B", run_length: 120, date: "2030-02-02" }), { gpu: "Test GPU B" });
  const first = importDataset(initial, JSON.stringify([run("z-port", { run_length: 300, date: "2030-01-01" }), machineB]), "first.json");
  assert.equal(JSON.stringify(initial), snapshot, "import is pure; prior state is untouched");
  assert.equal(initial.synthetic, true);
  assert.equal(first.state.synthetic, false);
  assert.equal(first.imported, 2);
  assert.equal(first.skipped, 0);
  assert.deepEqual(first.state.files, ["first.json"]);
  assert.equal(first.state.records.length, 2);
  assert.deepEqual(first.state.records.map((record) => record.rowId), [0, 1]);
  let html = renderApp(first.state);
  assert.doesNotMatch(html, /Synthetic sample data|amber-port|Sample Driver/i);
  assert.match(html, /Local measurements\.<\/strong> Showing 2 runs from 1 file: <span class="file-name">first\.json<\/span>\./);
  assert.equal((html.match(/<section class="group"/g) || []).length, 2);
  assert.ok(html.includes("first.json"));

  const sortState = toggleGroupSort(first.state, "group-0", "runLength");
  const secondRaw = run("a-port", { run_length: 777, date: "2030-02-03" });
  const second = importDataset(sortState, JSON.stringify({ measurements: [secondRaw] }), "second.json");
  assert.deepEqual(second.state.files, ["first.json", "second.json"]);
  assert.deepEqual(second.state.records.map((record) => record.rowId), [0, 1, 2]);
  assert.equal(second.state.nextRowId, 3);
  assert.deepEqual(second.state.sorts, sortState.sorts, "merging keeps existing per-table sorting");
  assert.equal(sortState.records.length, 2, "merge is pure");
  const groups = buildGroups(second.state.records, second.state.sorts);
  assert.equal(groups.length, 2);
  assert.deepEqual(portsIn(groups[0]), ["z-port", "a-port"], "existing ascending run-length sort stays in group 0 only");
  assert.deepEqual(portsIn(groups[1]), ["b-port"], "machine B / scene B table unchanged");
  html = renderApp(second.state);
  assert.match(html, /Showing 3 runs from 2 files: <span class="file-name">first\.json<\/span>, <span class="file-name">second\.json<\/span>\./);
  assert.ok(html.includes("first.json") && html.includes("second.json"));
  assert.equal((html.match(/<tr class="run/g) || []).length, 3);
  assert.equal((html.match(/data-sort-group="group-1"/g) || []).length, 4);
});

test("records with missing fields merge as Unknown, with notes, and all-bad files change nothing", () => {
  const initial = createInitialState();
  const partial = run("partial"); delete partial.machine.driver; delete partial.crashed; partial.run_length = "120";
  let result = importDataset(initial, JSON.stringify({ measurements: [partial, "not a run", partial] }), "partial.json");
  assert.equal(result.imported, 2);
  assert.equal(result.skipped, 1);
  assert.equal(result.fieldNotes.length, 6, "three notes on each of two rows");
  assert.equal(result.skippedNotes.length, 1);
  assert.match(result.skippedNotes[0], /record 2: not a run object; skipped\./);
  assert.equal(result.state.records.length, 2);
  assert.equal(result.state.issues.length, 7);
  const html = renderApp(result.state);
  assert.match(html, /Import notes<\/strong>/);
  assert.match(html, /partial\.json · record 1 · machine\.driver: is missing; shown as Unknown/);
  assert.match(html, /partial\.json · record 1 · run_length: must be a number of seconds; shown as Unknown/);
  assert.match(html, /Unknown — crash flag not reported/);
  assert.equal((html.match(/incomplete criteria/g) || []).length, 2);
  assert.equal((html.match(/1 run in this table/g) || []).length, 2);
  const partialGroups = buildGroups(result.state.records, result.state.sorts);
  assert.equal(partialGroups.length, 2, "the two incomplete records do not share a table");
  const before = JSON.stringify(result.state);
  assert.throws(() => importDataset(result.state, "[]", "empty.json"), /contains no runs/);
  assert.throws(() => importDataset(result.state, '{"measurements":["bad",null]}', "bad.json"), /no run objects found; nothing was imported/);
  assert.throws(() => importDataset(result.state, '{"records":["bad"]}', "legacy-bad.json"), /"measurements" array/);
  assert.throws(() => importDataset(result.state, "{oops", "broken.json"), /not valid JSON/);
  assert.equal(JSON.stringify(result.state), before);
  const more = Array.from({ length: 12 }, (_, index) => {
    const incomplete = run(`many-${index}`);
    delete incomplete.crashed;
    return incomplete;
  });
  const many = importDataset(result.state, JSON.stringify(more), "many.json");
  const manyHtml = renderApp(many.state);
  assert.match(manyHtml, /And 11 more notes\./, "nineteen notes in state, eight shown individually");
});

test("empty imported state and reset-shaped initial state render clear status", () => {
  const empty = renderApp({ synthetic: false, records: [], files: [], issues: [], sorts: {} });
  assert.match(empty, /Showing 0 runs from 0 files\./);
  assert.match(empty, /No runs to show/);
  assert.equal(createInitialState().records.length, SYNTHETIC_RECORDS.length);
  assert.ok(renderApp(createInitialState()).startsWith('<aside class="banner banner--sample"'));
});
