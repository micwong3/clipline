// Coach settings: event toggles and the list of generated clip bundles.

function fillCoachSettings(coach) {
  const next = { ...defaultCoachSettings(), ...(coach || {}) };
  const setCheck = (id, value) => {
    const node = document.getElementById(id);
    if (node) node.checked = !!value;
  };
  const setNumber = (id, value) => {
    const node = document.getElementById(id);
    if (node) node.value = String(value);
  };
  setCheck("set-coach-enabled", next.enabled);
  setCheck("set-coach-kills", next.clip_kills);
  setCheck("set-coach-deaths", next.clip_deaths);
  setCheck("set-coach-assists", next.clip_assists);
  setCheck("set-coach-multikills", next.clip_multikills);
  setCheck("set-coach-objectives", next.clip_objectives);
  setNumber("set-coach-pre", next.pre_roll_s);
  setNumber("set-coach-post", next.post_roll_s);
  setNumber("set-coach-gap", next.merge_gap_s);
}

function clampCoachNumber(value, max, fallback) {
  const number = Number(value);
  if (!Number.isFinite(number)) return fallback;
  return Math.min(max, Math.max(0, number));
}

function readCoachSettings() {
  const defaults = defaultCoachSettings();
  const checked = (id, fallback) => {
    const node = document.getElementById(id);
    return node ? node.checked : fallback;
  };
  const number = (id, max, fallback) => {
    const node = document.getElementById(id);
    return clampCoachNumber(node ? node.value : fallback, max, fallback);
  };
  let preRoll = number("set-coach-pre", 120, defaults.pre_roll_s);
  let postRoll = number("set-coach-post", 120, defaults.post_roll_s);
  if (preRoll + postRoll < 0.5) postRoll = Math.min(120, 0.5 - preRoll);
  return {
    enabled: checked("set-coach-enabled", defaults.enabled),
    clip_kills: checked("set-coach-kills", defaults.clip_kills),
    clip_deaths: checked("set-coach-deaths", defaults.clip_deaths),
    clip_assists: checked("set-coach-assists", defaults.clip_assists),
    clip_multikills: checked("set-coach-multikills", defaults.clip_multikills),
    clip_objectives: checked("set-coach-objectives", defaults.clip_objectives),
    pre_roll_s: preRoll,
    post_roll_s: postRoll,
    merge_gap_s: number("set-coach-gap", 60, defaults.merge_gap_s),
  };
}

function coachStatus(text) {
  const node = document.getElementById("coach-status");
  if (node) node.textContent = text;
}

function renderCoachMatches(matches) {
  const list = document.getElementById("coach-match-list");
  if (!list) return;
  list.replaceChildren();
  if (!matches.length) {
    const empty = document.createElement("p");
    empty.className = "hint";
    empty.textContent = "No coach clips yet. Finish a full-session League recording and they will show up here.";
    list.append(empty);
    return;
  }
  for (const match of matches) {
    const row = document.createElement("div");
    row.className = "setting-row";
    const info = document.createElement("div");
    info.className = "setting-info";
    const title = document.createElement("strong");
    title.textContent = match.session_name || "Session";
    const detail = document.createElement("span");
    const count = Number(match.clip_count) || 0;
    const status = match.status || "unknown";
    const extra = match.message ? ` ${match.message}` : "";
    detail.textContent = `${count} clip${count === 1 ? "" : "s"} · ${status}.${extra}`;
    info.append(title, detail);
    const button = document.createElement("button");
    button.type = "button";
    button.textContent = "Rebuild";
    button.addEventListener("click", () => rebuildCoachMatch(match.session_dir, button));
    row.append(info, button);
    list.append(row);
  }
}

async function refreshCoachMatches() {
  if (typeof invoke !== "function") return;
  try {
    const matches = await invoke("coach_list_matches");
    coachStatus("Clips are saved in each session folder under coach/.");
    renderCoachMatches(Array.isArray(matches) ? matches : []);
  } catch (error) {
    coachStatus(String(error));
  }
}

async function rebuildCoachMatch(sessionDir, button) {
  if (!sessionDir || typeof invoke !== "function") return;
  if (button) button.disabled = true;
  coachStatus("Rebuilding coach clips from the saved settings…");
  try {
    await invoke("coach_rebuild_bundles", { sessionDir });
    await refreshCoachMatches();
  } catch (error) {
    coachStatus(String(error));
  } finally {
    if (button) button.disabled = false;
  }
}

const coachRefreshButton = document.getElementById("coach-refresh");
if (coachRefreshButton) coachRefreshButton.addEventListener("click", () => refreshCoachMatches());
