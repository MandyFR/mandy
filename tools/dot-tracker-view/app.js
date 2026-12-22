// Shared by the browser (static ES module) and Node tests (no DOM needed for the model/view).
// SYNTHETIC_RECORDS is an invented fixture in the DOT measurement shape. `crashed` is an
// optional view-only display hint outside that format: the canonical schema does not define it.

// Plain text only: these outputs are escaped by the renderer, never parsed as markup or links.
const readText = (value, field, warnings) => {
  if (typeof value === "string" && value.trim() !== "") {
    const raw = value.trim();
    return { known: true, text: raw, token: JSON.stringify(["string", raw]) };
  }
  const why = value === undefined || value === null ? "is missing"
    : typeof value === "string" ? "is empty" : "must be a nonblank string";
  warnings.push({ field, message: `${why}; shown as Unknown` });
  return UNKNOWN;
};

export const SYNTHETIC_RECORDS = Object.freeze([
  {
    "port": "zephyr-port",
    "version": "2.0.0-sample",
    "machine": {
      "gpu": "Aster X1 (fictional)",
      "cpu": "Bramble 8-core (fictional)",
      "driver": "Sample Driver 1.0 (fictional)",
      "ram": 32
    },
    "setting": {
      "output": "1440p (fictional)",
      "upscaler": "Lumen Up (fictional)",
      "upscaler_mode": "Balanced (fictional)",
      "rt": "Off (fictional)",
      "frame_generation": "Off (fictional)"
    },
    "scene": "Fictional harbour loop",
    "run_length": 1830,
    "crashed": false,
    "source": "https://example.invalid/dot/sample/zephyr.json",
    "date": "2026-01-01"
  },
  {
    "port": "cedar-port",
    "version": "2.0.0-sample",
    "machine": {
      "gpu": "Aster X1 (fictional)",
      "cpu": "Bramble 8-core (fictional)",
      "driver": "Sample Driver 1.0 (fictional)",
      "ram": 32
    },
    "setting": {
      "output": "1440p (fictional)",
      "upscaler": "Lumen Up (fictional)",
      "upscaler_mode": "Balanced (fictional)",
      "rt": "Off (fictional)",
      "frame_generation": "Off (fictional)"
    },
    "scene": "Fictional harbour loop",
    "run_length": 412,
    "crashed": true,
    "source": "https://example.invalid/dot/sample/cedar.json",
    "date": "2026-01-01"
  },
  {
    "port": "amber-port",
    "version": "2.0.0-sample",
    "machine": {
      "gpu": "Aster X1 (fictional)",
      "cpu": "Bramble 8-core (fictional)",
      "driver": "Sample Driver 1.0 (fictional)",
      "ram": 32
    },
    "setting": {
      "output": "1440p (fictional)",
      "upscaler": "Lumen Up (fictional)",
      "upscaler_mode": "Balanced (fictional)",
      "rt": "Off (fictional)",
      "frame_generation": "Off (fictional)"
    },
    "scene": "Fictional harbour loop",
    "run_length": 950,
    "crashed": false,
    "source": "bridge:1000000003",
    "date": "2026-01-02"
  },
  {
    "port": "bravo-port",
    "version": "2.1.0-sample",
    "machine": {
      "gpu": "Cinder V2 (fictional)",
      "cpu": "Dune 6-core (fictional)",
      "driver": "Sample Driver 2.0 (fictional)",
      "ram": 16
    },
    "setting": {
      "output": "1080p (fictional)",
      "upscaler": "Dawn Scaling (fictional)",
      "upscaler_mode": "Quality (fictional)",
      "rt": "On (fictional)",
      "frame_generation": "2x (fictional)"
    },
    "scene": "Fictional ridge road",
    "run_length": 1680,
    "crashed": false,
    "source": "https://example.invalid/dot/sample/bravo.json",
    "date": "2026-01-03"
  },
  {
    "port": "delta-port",
    "version": "2.1.0-sample",
    "machine": {
      "gpu": "Cinder V2 (fictional)",
      "cpu": "Dune 6-core (fictional)",
      "driver": "Sample Driver 2.0 (fictional)",
      "ram": 16
    },
    "setting": {
      "output": "1080p (fictional)",
      "upscaler": "Dawn Scaling (fictional)",
      "upscaler_mode": "Quality (fictional)",
      "rt": "On (fictional)",
      "frame_generation": "2x (fictional)"
    },
    "scene": "Fictional ridge road",
    "run_length": 1205,
    "crashed": false,
    "source": "bridge:1000000005",
    "date": "2026-01-03"
  },
  {
    "port": "alpha-port",
    "version": "2.1.0-sample",
    "machine": {
      "gpu": "Aster X1 (fictional)",
      "cpu": "Bramble 8-core (fictional)",
      "driver": "Sample Driver 1.0 (fictional)",
      "ram": 32
    },
    "setting": {
      "output": "1440p (fictional)",
      "upscaler": "Lumen Up (fictional)",
      "upscaler_mode": "Balanced (fictional)",
      "rt": "On (fictional)",
      "frame_generation": "Off (fictional)"
    },
    "scene": "Fictional harbour loop",
    "run_length": 740,
    "crashed": false,
    "source": "https://example.invalid/dot/sample/alpha.json",
    "date": "2026-01-04"
  }
]);

export const SORT_KEYS = Object.freeze(["port", "version", "runLength", "status"]);
const MACHINE_FIELDS = Object.freeze(["gpu", "cpu", "ram", "driver"]);
const SETTING_FIELDS = Object.freeze(["output", "upscaler", "upscaler_mode", "rt", "frame_generation"]);
const MACHINE_LABELS = Object.freeze({ gpu: "GPU", cpu: "CPU", ram: "RAM", driver: "Driver" });
const SETTING_LABELS = Object.freeze({ output: "Output", upscaler: "Upscaler", upscaler_mode: "Upscaler mode", rt: "Ray tracing (RT)", frame_generation: "Frame generation" });
const DEFAULT_SORT = Object.freeze({ key: "port", direction: "asc" });
const UNKNOWN = Object.freeze({ known: false, type: "unknown", text: "Unknown", token: null });
const STATUS_VIEW = Object.freeze({
  crashed: Object.freeze({ key: "crashed", icon: "⚠", label: "Crashed — run cut short", sortText: "Crashed" }),
  completed: Object.freeze({ key: "completed", icon: "✓", label: "Completed", sortText: "Completed" }),
  unknown: Object.freeze({ key: "unknown", icon: "?", label: "Unknown — crash flag not reported", sortText: "Unknown" })
});
const COLUMNS = Object.freeze([
  { key: "port", label: "Port" },
  { key: "version", label: "Version" },
  { key: "runLength", label: "Run length" },
  { key: "status", label: "Run status" },
  { key: null, label: "Source" },
  { key: null, label: "Date" }
]);
const collator = new Intl.Collator("en", { sensitivity: "base" });
const isObject = (value) => value !== null && typeof value === "object" && !Array.isArray(value);

// RAM is a finite JSON number of gigabytes, within the canonical 1–4096 GB range.
const readRam = (value, warnings) => {
  if (typeof value === "number" && Number.isFinite(value) && value >= 1 && value <= 4096) {
    const raw = Object.is(value, -0) ? 0 : value;
    const number = String(raw);
    return { known: true, number: value, text: `${number} GB`, token: JSON.stringify(["number", number]) };
  }
  const why = value === undefined || value === null ? "is missing"
    : typeof value !== "number" ? "must be a number of GB, not text or another type"
    : !Number.isFinite(value) ? "is not finite"
    : "must be between 1 and 4096 GB";
  warnings.push({ field: "machine.ram", message: `${why}; shown as Unknown` });
  return UNKNOWN;
};

// A known source/date is display-only, never a reason to treat an incomplete identity as complete.
const readLabel = (value, field, warnings) => {
  if (typeof value === "string" && value.trim() !== "") {
    const raw = value.trim();
    return { known: true, text: raw, token: JSON.stringify(["string", raw]) };
  }
  return warnings ? readText(value, field, warnings) : UNKNOWN;
};

function readSection(raw, property, fields, warnings) {
  const object = isObject(raw[property]) ? raw[property] : null;
  if (!object) {
    warnings.push({ field: property, message: "is missing or not an object; its fields are shown as Unknown" });
    return Object.fromEntries(fields.map((name) => [name, UNKNOWN]));
  }
  return Object.fromEntries(fields.map((name) => [name, name === "ram" && property === "machine"
    ? readRam(object[name], warnings)
    : readText(object[name], `${property}.${name}`, warnings)]));
}

export function normalizeRecord(raw, rowId) {
  if (!isObject(raw)) throw new TypeError("A run must be a JSON object.");
  const warnings = [];
  const machine = readSection(raw, "machine", MACHINE_FIELDS, warnings);
  const setting = readSection(raw, "setting", SETTING_FIELDS, warnings);
  const port = readText(raw.port, "port", warnings);
  const version = readText(raw.version, "version", warnings);
  const scene = readText(raw.scene, "scene", warnings);
  const source = readLabel(raw.source, "source", null);
  const date = readLabel(raw.date, "date", null);
  let runLength = null;
  if (typeof raw.run_length === "number" && Number.isFinite(raw.run_length) && raw.run_length > 0 && raw.run_length <= 86400) {
    runLength = Object.is(raw.run_length, -0) ? 0 : raw.run_length;
  } else {
    const why = raw.run_length === undefined || raw.run_length === null ? "is missing"
      : typeof raw.run_length !== "number" ? "must be a number of seconds"
      : !Number.isFinite(raw.run_length) ? "must be finite"
      : "must be greater than 0 and no more than 86400 seconds";
    warnings.push({
      field: "run_length",
      message: `${why}; shown as Unknown`
    });
  }
  let status = "unknown";
  if (raw.crashed === true) status = "crashed";
  else if (raw.crashed === false) status = "completed";
  else {
    warnings.push({
      field: "crashed",
      message: raw.crashed === undefined || raw.crashed === null
        ? "is missing; run status is Unknown"
        : "must be true or false; run status is Unknown"
    });
  }
  // Fixed field positions with explicit JSON tokens: a delimiter inside a value cannot shift another field.
  const criteriaKey = JSON.stringify([
    ...MACHINE_FIELDS.map((name) => machine[name].token),
    ...SETTING_FIELDS.map((name) => setting[name].token),
    scene.token
  ]);
  // An incomplete identity cannot establish that two runs match: each such run owns a table.
  const complete = [...MACHINE_FIELDS.map((name) => machine[name]), ...SETTING_FIELDS.map((name) => setting[name]), scene].every((cell) => cell.known);
  const groupingKey = complete ? criteriaKey : JSON.stringify(["incomplete", rowId, criteriaKey]);
  return { rowId, port, version, machine, setting, scene, runLength, status, source, date, criteriaKey, groupingKey, complete, warnings };
}

export function parseDataset(text) {
  if (typeof text !== "string") throw new TypeError("Dataset text must be a string.");
  let data;
  try {
    data = JSON.parse(text.replace(/^\uFEFF/, ""));
  } catch {
    throw new Error("File is not valid JSON.");
  }
  const rows = Array.isArray(data) ? data : isObject(data) && Array.isArray(data.measurements) ? data.measurements : null;
  if (!rows) throw new Error('Expected a JSON array of runs or an object with a "measurements" array.');
  if (rows.length === 0) throw new Error("The file contains no runs.");
  return rows;
}

export function createInitialState() {
  const records = SYNTHETIC_RECORDS.map((raw, index) => normalizeRecord(raw, index));
  return { synthetic: true, records, nextRowId: records.length, files: [], issues: [], sorts: {} };
}

// A first real upload replaces the sample; later uploads append. Nothing is ever silently deduplicated.
export function importDataset(state, text, label = "dataset.json") {
  const incoming = parseDataset(text);
  const replacingSample = state.synthetic === true;
  const firstId = replacingSample ? 0 : state.nextRowId;
  const rows = [];
  const issues = [];
  incoming.forEach((raw, index) => {
    if (!isObject(raw)) {
      issues.push(`${label} · record ${index + 1}: not a run object; skipped.`);
      return;
    }
    const record = normalizeRecord(raw, firstId + rows.length);
    rows.push(record);
    for (const warning of record.warnings) issues.push(`${label} · record ${index + 1} · ${warning.field}: ${warning.message}`);
  });
  if (rows.length === 0) throw new Error(`${label}: no run objects found; nothing was imported.`);
  const skipped = incoming.length - rows.length;
  return {
    state: {
      ...state,
      synthetic: false,
      records: [...(replacingSample ? [] : state.records), ...rows],
      nextRowId: firstId + rows.length,
      files: [...(replacingSample ? [] : state.files), label],
      issues: [...(replacingSample ? [] : state.issues), ...issues],
      sorts: replacingSample ? {} : state.sorts
    },
    imported: rows.length,
    skipped,
    issues,
    skippedNotes: issues.filter((issue) => issue.endsWith("skipped.")),
    fieldNotes: rows.flatMap((record) => record.warnings)
  };
}

function readSort(sort) {
  return sort && SORT_KEYS.includes(sort.key) && (sort.direction === "asc" || sort.direction === "desc") ? sort : DEFAULT_SORT;
}

export function nextSort(current, key) {
  if (!SORT_KEYS.includes(key)) throw new RangeError(`Unknown sort column: ${key}`);
  const now = readSort(current);
  return { key, direction: now.key === key && now.direction === "asc" ? "desc" : "asc" };
}

// Sort state is keyed by a group's id, never by a record or by the whole library.
export function toggleGroupSort(state, groupId, key) {
  if (typeof groupId !== "string" || groupId === "") throw new TypeError("groupId must be a non-empty string");
  const sorts = isObject(state.sorts) ? state.sorts : {};
  return { ...state, sorts: { ...sorts, [groupId]: nextSort(sorts[groupId], key) } };
}

function sortValue(record, key) {
  if (key === "runLength") return record.runLength ?? null;
  if (key === "status") {
    if (record.status === "unknown") return null;
    const view = STATUS_VIEW[record.status];
    return { text: view.sortText, token: JSON.stringify(["status", record.status]) };
  }
  const cell = record[key];
  return cell && cell.known ? cell : null;
}

function compareCode(a, b) {
  return a < b ? -1 : a > b ? 1 : 0;
}

function comparePrimary(a, b, key) {
  const left = sortValue(a, key);
  const right = sortValue(b, key);
  if (left === null || right === null) return left === right ? 0 : left === null ? 1 : -1;
  if (key === "runLength") return compareCode(left, right);
  return collator.compare(left.text, right.text) || compareCode(left.token, right.token);
}

export function sortGroupRecords(records, sort) {
  const order = readSort(sort);
  // Missing values are sorted last explicitly: null coerces to zero in a numeric comparator.
  return [...records].sort((a, b) => {
    const primary = comparePrimary(a, b, order.key);
    if (primary !== 0) {
      const missing = sortValue(a, order.key) === null || sortValue(b, order.key) === null;
      return order.direction === "desc" && !missing ? -primary : primary;
    }
    // Ties always use ascending Port, ascending Version, then load order, whatever the primary direction.
    return comparePrimary(a, b, "port") || comparePrimary(a, b, "version") || a.rowId - b.rowId;
  });
}

export function buildGroups(records, sorts = {}) {
  const grouped = new Map();
  for (const record of records) {
    let bucket = grouped.get(record.groupingKey);
    if (!bucket) {
      bucket = {
        id: `group-${grouped.size}`, criteriaKey: record.criteriaKey, complete: record.complete,
        machine: record.machine, setting: record.setting, scene: record.scene, records: []
      };
      grouped.set(record.groupingKey, bucket);
    }
    bucket.records.push(record);
  }
  const chosen = isObject(sorts) ? sorts : {};
  return Array.from(grouped.values(), (bucket) => {
    const sort = readSort(Object.hasOwn(chosen, bucket.id) ? chosen[bucket.id] : undefined);
    return { ...bucket, sort, records: sortGroupRecords(bucket.records, sort) };
  });
}

export function escapeHtml(value) {
  const entities = { "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" };
  return String(value).replace(/[&<>"']/g, (character) => entities[character]);
}

export function formatRunLength(seconds) {
  return typeof seconds === "number" && Number.isFinite(seconds) && seconds >= 0 ? `${seconds} s` : "Unknown";
}

function renderCell(cell) {
  return cell.known ? escapeHtml(cell.text) : '<span class="unknown">Unknown</span>';
}

function renderFacts(title, fields, labels, values) {
  const items = fields.map((name) => `<div class="fact"><dt>${labels[name]}</dt><dd>${renderCell(values[name])}</dd></div>`).join("");
  return `<div class="fact-set"><h3>${title}</h3><dl>${items}</dl></div>`;
}

export function renderGroup(group) {
  const sort = readSort(group.sort);
  const titleId = `${group.id}-title`;
  const headers = COLUMNS.map((column) => {
    if (!column.key) return `<th scope="col"><span class="col-label">${column.label}</span></th>`;
    const active = sort.key === column.key;
    const ascending = sort.direction === "asc";
    const ariaSort = active ? (ascending ? "ascending" : "descending") : "none";
    const mark = active ? (ascending ? "▲" : "▼") : "↕";
    const next = active && ascending ? "descending" : "ascending";
    return `<th scope="col" aria-sort="${ariaSort}"><button type="button" class="sort-button${active ? " is-active" : ""}" data-sort-group="${group.id}" data-sort-key="${column.key}" aria-label="${column.label}: sort this table only, ${next} order" title="Sort only this table by ${column.label} (${next})">${column.label}<span class="sort-mark" aria-hidden="true">${mark}</span></button></th>`;
  }).join("");
  const rows = group.records.map((record) => {
    const status = STATUS_VIEW[record.status] || STATUS_VIEW.unknown;
    const crashed = record.status === "crashed";
    return `<tr class="run${crashed ? " run--crashed" : ""}" data-row-id="${record.rowId}"><th scope="row">${renderCell(record.port)}</th><td>${renderCell(record.version)}</td><td class="num">${escapeHtml(formatRunLength(record.runLength))}</td><td><span class="badge badge--${status.key}"><span class="badge-mark" aria-hidden="true">${status.icon}</span>${status.label}</span></td><td>${renderCell(record.source)}</td><td>${renderCell(record.date)}</td></tr>`;
  }).join("\n");
  const count = group.records.length;
  const crashedCount = group.records.filter((record) => record.status === "crashed").length;
  return `<section class="group" data-group="${group.id}" aria-labelledby="${titleId}">
  <header class="group-head">
    <div><p class="eyebrow">Scene${group.complete === false ? " · incomplete criteria" : ""}</p><h2 id="${titleId}">${renderCell(group.scene)}</h2>${group.complete === false ? '<p class="group-note">At least one criterion is Unknown. This run cannot be matched to another, so it has its own table.</p>' : ""}</div>
    <p class="run-count">${count} run${count === 1 ? "" : "s"} in this table${crashedCount ? ` · ${crashedCount} crashed` : ""}</p>
  </header>
  <div class="criteria">
    ${renderFacts("Machine", MACHINE_FIELDS, MACHINE_LABELS, group.machine)}
    ${renderFacts("Settings", SETTING_FIELDS, SETTING_LABELS, group.setting)}
  </div>
  <div class="table-scroll" role="region" aria-labelledby="${titleId}" tabindex="0">
    <table>
      <caption class="sr-only">Runs for ${escapeHtml(group.scene.text)}. Sorting here changes this table only.</caption>
      <thead><tr>${headers}</tr></thead>
      <tbody>
${rows}
      </tbody>
    </table>
  </div>
</section>`;
}

export function renderApp(state) {
  const records = Array.isArray(state.records) ? state.records : [];
  const groups = buildGroups(records, state.sorts);
  const synthetic = state.synthetic === true;
  const count = records.length;
  const files = Array.isArray(state.files) ? state.files.length : 0;
  const loadedFiles = (Array.isArray(state.files) ? state.files : []).map((name) => `<span class="file-name">${escapeHtml(name)}</span>`).join(", ");
  const banner = synthetic
    ? '<aside class="banner banner--sample" aria-label="Synthetic sample data"><strong>Synthetic sample data.</strong> These runs are invented for this preview, not measurements of real hardware or software. Upload a JSON file to replace them.</aside>'
    : `<aside class="banner banner--loaded" aria-label="Loaded measurements"><strong>Local measurements.</strong> Showing ${count} run${count === 1 ? "" : "s"} from ${files} file${files === 1 ? "" : "s"}${loadedFiles ? `: ${loadedFiles}` : ""}. Only runs matching every criterion above a table appear in that table.</aside>`;
  const issues = Array.isArray(state.issues) ? state.issues : [];
  let notes = "";
  if (issues.length) {
    const shown = issues.slice(0, 8);
    notes = `<aside class="issues" aria-label="Import notes"><strong>Import notes</strong><ul>${shown.map((issue) => `<li>${escapeHtml(issue)}</li>`).join("")}</ul>${issues.length > shown.length ? `<p>And ${issues.length - shown.length} more note${issues.length - shown.length === 1 ? "" : "s"}.</p>` : ""}</aside>`;
  }
  const tables = groups.length
    ? groups.map(renderGroup).join("\n")
    : '<p class="empty">No runs to show. Load a JSON file or reset to the sample.</p>';
  return `${banner}\n${notes}\n${tables}`;
}

function mount() {
  const view = document.getElementById("view");
  const input = document.getElementById("file-input");
  const reset = document.getElementById("reset");
  const statusLine = document.getElementById("file-status");
  if (!view || !input || !reset || !statusLine) return;
  let state = createInitialState();
  let busy = false;
  const plural = (number, word) => `${number} ${word}${number === 1 ? "" : "s"}`;
  const draw = (announcement) => {
    view.innerHTML = renderApp(state);
    if (announcement !== undefined) statusLine.textContent = announcement;
  };
  draw(`Showing ${plural(state.records.length, "synthetic sample run")}; no real measurements are loaded.`);

  input.addEventListener("change", async () => {
    if (busy) return;
    const chosen = Array.from(input.files || []);
    if (!chosen.length) return;
    busy = true;
    let imported = 0;
    let loadedFiles = 0;
    const failures = [];
    for (const file of chosen) {
      const name = file.name || "dataset.json";
      try {
        const result = importDataset(state, await file.text(), name);
        state = result.state;
        imported += result.imported;
        loadedFiles += 1;
      } catch (error) {
        failures.push(`${name}: ${error instanceof Error ? error.message : "could not be read."}`);
      }
    }
    input.value = "";
    busy = false;
    const parts = [];
    if (imported) parts.push(`Imported ${plural(imported, "run")} from ${plural(loadedFiles, "file")}.`);
    if (failures.length) parts.push(`Not imported: ${failures.join(" ")}`);
    if (state.issues.length) parts.push(`${plural(state.issues.length, "import note")} listed above.`);
    draw(parts.join(" ") || "Nothing was imported.");
  });

  reset.addEventListener("click", () => {
    if (busy) return;
    state = createInitialState();
    input.value = "";
    draw(`Sample restored: ${plural(state.records.length, "invented run")}. No real measurements are loaded.`);
  });

  view.addEventListener("click", (event) => {
    const target = event.target instanceof Element ? event.target.closest("button[data-sort-group][data-sort-key]") : null;
    if (!target) return;
    const { sortGroup, sortKey } = target.dataset;
    state = toggleGroupSort(state, sortGroup, sortKey);
    draw();
    const replacement = view.querySelector(`button[data-sort-group="${sortGroup}"][data-sort-key="${sortKey}"]`);
    if (replacement) replacement.focus({ preventScroll: true });
  });
}

if (typeof document !== "undefined") mount();
