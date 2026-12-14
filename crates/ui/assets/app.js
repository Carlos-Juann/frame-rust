(() => {
  "use strict";

  const WE_TYPES = ["Scene", "Video", "Web", "Application"];
  const WE_RATINGS = ["Everyone", "Questionable", "Mature"];
  const WE_RESOLUTIONS = [
    "1920 x 1080",
    "2560 x 1440",
    "3840 x 2160",
    "3440 x 1440",
    "3840 x 1080",
    "Portrait",
  ];
  const WE_GENRES = [
    "Abstract",
    "Animal",
    "Anime",
    "Cartoon",
    "CGI",
    "Cyberpunk",
    "Fantasy",
    "Game",
    "Landscape",
    "Medieval",
    "Meme",
    "Music",
    "Nature",
    "Pixel art",
    "Relaxing",
    "Retro",
    "Sci-Fi",
    "Space",
    "Technology",
    "Vehicle",
  ];

  const state = {
    view: "installed",
    library: [],
    scannedRoots: [],
    monitors: [],
    settings: null,
    status: {
      state: "stopped",
      activePath: null,
      activeTitle: null,
      workerCount: 0,
      pid: null,
      memoryMb: null,
      paused: false,
      muted: false,
      lastError: null,
    },
    configPath: "",
    selectedKey: null,
    ctxTargetKey: null,
    sortBy: "title",
    density: "medium",
    search: "",
    draftProps: {},
    extraDirsDraft: [],
    toastTimer: null,
    appVersion: "1.0.0",
    weInstalled: false,
    catalog: [],
    catalogSelectedId: null,
    discoverSource: "workshop",
    updateInfo: null,
    updateModalOpen: false,
    updateAutoPromptedVersion: null,
    updateProgress: null,

    // Installed / Favorites Filter Results drawer state
    libFilters: {
      audioOnly: false,
      mediaOnly: false,
      customizableOnly: false,
      hideAnime: false,
      types: new Set(WE_TYPES),
      ratings: new Set(WE_RATINGS),
      tags: new Set(), // empty = all tags allowed
    },

    // Steam Workshop Discover state + Filter Results drawer state
    workshop: {
      loaded: false,
      loading: false,
      page: 1,
      totalPages: 1,
      totalCount: 0,
      items: [],
      selectedId: null,
      error: null,
      filters: {
        approved: false,
        audio: false,
        customizable: false,
        hideAnime: false,
        types: new Set(),
        rating: "Everyone",
        resolution: "",
        genres: new Set(),
      },
    },
  };

  function post(payload) {
    if (window.ipc && typeof window.ipc.postMessage === "function") {
      window.ipc.postMessage(JSON.stringify(payload));
    }
  }

  function normPath(p) {
    if (!p) return "";
    return p.trim().replace(/[\\/]+$/, "").replace(/\\/g, "/").toLowerCase();
  }

  function applyWindowsAccent(accent) {
    if (!accent) return;
    const root = document.documentElement.style;
    if (accent.base) root.setProperty("--accent", accent.base);
    if (accent.hover) root.setProperty("--accent-hover", accent.hover);
    if (accent.subtle) root.setProperty("--accent-subtle", accent.subtle);
    if (accent.textOnAccent) root.setProperty("--text-on-accent", accent.textOnAccent);
  }

  function updateSliderFill(inp) {
    const min = Number(inp.min || 0);
    const max = Number(inp.max || 100);
    const val = Number(inp.value || 0);
    const pct = max > min ? ((val - min) / (max - min)) * 100 : 0;
    inp.style.setProperty("--pct", `${Math.max(0, Math.min(100, pct))}%`);
  }

  function formatBytes(bytes) {
    if (!bytes) return "Unknown size";
    if (bytes >= 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`;
    if (bytes >= 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
    return `${Math.max(1, Math.round(bytes / 1024))} KB`;
  }

  function formatCount(n) {
    if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(1)}M`;
    if (n >= 1_000) return `${(n / 1_000).toFixed(1)}K`;
    return String(n || 0);
  }

  function weColorToHex(raw) {
    if (typeof raw !== "string") return "#ffffff";
    const parts = raw.trim().split(/[\s,]+/).map(Number).filter((n) => !Number.isNaN(n));
    if (parts.length < 3) return "#ffffff";
    const scale = parts.slice(0, 3).some((v) => v > 1.01) ? 1 : 255;
    const hex = parts.slice(0, 3)
      .map((v) => Math.max(0, Math.min(255, Math.round(v * scale))).toString(16).padStart(2, "0"))
      .join("");
    return "#" + hex;
  }

  function hexToWeColor(hex) {
    const clean = (hex || "#ffffff").replace(/^#/, "");
    if (clean.length !== 6) return "1 1 1";
    const r = (parseInt(clean.slice(0, 2), 16) / 255).toFixed(5);
    const g = (parseInt(clean.slice(2, 4), 16) / 255).toFixed(5);
    const b = (parseInt(clean.slice(4, 6), 16) / 255).toFixed(5);
    return `${r} ${g} ${b}`;
  }

  function showToast(kind, message) {
    const el = document.getElementById("toast");
    if (!el) return;
    el.hidden = false;
    el.className = `toast is-${kind || "info"}`;
    el.textContent = message;
    if (state.toastTimer) clearTimeout(state.toastTimer);
    state.toastTimer = setTimeout(() => { el.hidden = true; }, 3600);
  }

  window.__frameReceiveState = function (snapshot) {
    if (snapshot.accent) applyWindowsAccent(snapshot.accent);
    state.library = snapshot.library || [];
    state.scannedRoots = snapshot.scannedRoots || [];
    state.monitors = snapshot.monitors || [];
    state.settings = snapshot.settings || state.settings;
    state.status = snapshot.status || state.status;
    state.configPath = snapshot.configPath || state.configPath;
    state.appVersion = snapshot.appVersion || state.appVersion;
    state.weInstalled = Boolean(snapshot.weInstalled);
    state.catalog = snapshot.catalog || [];
    if (!state.catalog.some((c) => c.id === state.catalogSelectedId)) {
      state.catalogSelectedId = state.catalog[0] ? state.catalog[0].id : null;
    }
    if (snapshot.updateInfo !== undefined) {
      const prevVer = state.updateInfo && state.updateInfo.latestVersion;
      state.updateInfo = snapshot.updateInfo;
      if (
        state.updateInfo
        && state.updateInfo.updateAvailable
        && state.updateInfo.latestVersion
        && state.updateAutoPromptedVersion !== state.updateInfo.latestVersion
      ) {
        state.updateAutoPromptedVersion = state.updateInfo.latestVersion;
        state.updateModalOpen = true;
      } else if (
        prevVer
        && state.updateInfo
        && !state.updateInfo.updateAvailable
      ) {
        state.updateModalOpen = false;
      }
    }

    if (state.settings) {
      state.extraDirsDraft = [...(state.settings.extraLibraryDirs || [])];
    }

    if (state.workshop.items.length > 0) {
      const ids = new Set(state.library.map((w) => w.id));
      state.workshop.items.forEach((it) => { it.installed = ids.has(it.id); });
    }

    const exists = state.library.some((w) => w.key === state.selectedKey);
    if (!exists) {
      const activeNorm = normPath(state.status.activePath);
      const activeMatch = activeNorm
        ? state.library.find((w) => w.normKey === activeNorm)
        : null;
      state.selectedKey = activeMatch
        ? activeMatch.key
        : (state.library[0] ? state.library[0].key : null);
    }
    resetDraftFromSelected();

    if (snapshot.toast && snapshot.toast.message) {
      showToast(snapshot.toast.kind, snapshot.toast.message);
    }

    renderAll();
  };

  window.__frameReceiveStatus = function (status) {
    state.status = status || state.status;
    renderTopLiveStatus();
    renderStatusbar();
  };

  window.__frameReceiveWorkshop = function (res) {
    state.workshop.loading = false;
    state.workshop.loaded = true;
    state.workshop.page = res.page || 1;
    state.workshop.totalPages = res.totalPages || 1;
    state.workshop.totalCount = res.totalCount || 0;
    state.workshop.items = res.items || [];
    state.workshop.error = res.error || null;
    if (!state.workshop.items.some((i) => i.id === state.workshop.selectedId)) {
      state.workshop.selectedId = state.workshop.items[0] ? state.workshop.items[0].id : null;
    }
    renderWorkshop();
  };

  window.__frameUpdateProgress = function (prog) {
    state.updateProgress = prog || null;
    if (prog && prog.stage && prog.stage !== "idle") {
      state.updateModalOpen = true;
    }
    renderUpdateBanner();
  };

  function buildFilterDrawers() {
    // 1. Installed Filter Drawer checkboxes
    const libTypesEl = document.getElementById("lib-f-types");
    libTypesEl.innerHTML = "";
    for (const t of WE_TYPES) {
      libTypesEl.appendChild(makeCheckbox(t, state.libFilters.types.has(t), (checked) => {
        if (checked) state.libFilters.types.add(t); else state.libFilters.types.delete(t);
        updateFilterBadges();
        renderGrid();
      }));
    }

    const libRatingsEl = document.getElementById("lib-f-ratings");
    libRatingsEl.innerHTML = "";
    for (const r of WE_RATINGS) {
      libRatingsEl.appendChild(makeCheckbox(r, state.libFilters.ratings.has(r), (checked) => {
        if (checked) state.libFilters.ratings.add(r); else state.libFilters.ratings.delete(r);
        updateFilterBadges();
        renderGrid();
      }));
    }

    const libTagsEl = document.getElementById("lib-f-tags");
    libTagsEl.innerHTML = "";
    for (const g of WE_GENRES) {
      libTagsEl.appendChild(makeCheckbox(g, state.libFilters.tags.has(g), (checked) => {
        if (checked) state.libFilters.tags.add(g); else state.libFilters.tags.delete(g);
        updateFilterBadges();
        renderGrid();
      }));
    }

    // 2. Steam Workshop Filter Drawer checkboxes
    const wsTypesEl = document.getElementById("ws-f-types");
    wsTypesEl.innerHTML = "";
    for (const t of WE_TYPES) {
      wsTypesEl.appendChild(makeCheckbox(t, state.workshop.filters.types.has(t), (checked) => {
        if (checked) state.workshop.filters.types.add(t); else state.workshop.filters.types.delete(t);
        updateFilterBadges();
        fetchWorkshop(1);
      }));
    }

    const wsRatingsEl = document.getElementById("ws-f-ratings");
    wsRatingsEl.innerHTML = "";
    for (const r of ["Everyone", "Questionable", "Mature", "All"]) {
      const lbl = document.createElement("label");
      lbl.className = "we-check";
      const inp = document.createElement("input");
      inp.type = "radio";
      inp.name = "ws-rating-radio";
      inp.value = r;
      inp.checked = state.workshop.filters.rating === r;
      inp.addEventListener("change", () => {
        state.workshop.filters.rating = r;
        updateFilterBadges();
        fetchWorkshop(1);
      });
      const sp = document.createElement("span");
      sp.textContent = r;
      lbl.appendChild(inp);
      lbl.appendChild(sp);
      wsRatingsEl.appendChild(lbl);
    }

    const wsResEl = document.getElementById("ws-f-resolutions");
    wsResEl.innerHTML = "";
    for (const res of WE_RESOLUTIONS) {
      wsResEl.appendChild(makeCheckbox(res, state.workshop.filters.resolution === res, (checked) => {
        state.workshop.filters.resolution = checked ? res : "";
        // Single-select resolution for clean Steam tag query
        wsResEl.querySelectorAll("input").forEach((box) => {
          if (box.dataset.val !== res) box.checked = false;
        });
        updateFilterBadges();
        fetchWorkshop(1);
      }));
    }

    const wsGenresEl = document.getElementById("ws-f-genres");
    wsGenresEl.innerHTML = "";
    for (const g of WE_GENRES) {
      wsGenresEl.appendChild(makeCheckbox(g, state.workshop.filters.genres.has(g), (checked) => {
        if (checked) state.workshop.filters.genres.add(g); else state.workshop.filters.genres.delete(g);
        updateFilterBadges();
        fetchWorkshop(1);
      }));
    }
  }

  function makeCheckbox(labelText, initialChecked, onChange) {
    const lbl = document.createElement("label");
    lbl.className = "we-check";
    const inp = document.createElement("input");
    inp.type = "checkbox";
    inp.checked = initialChecked;
    inp.dataset.val = labelText;
    inp.addEventListener("change", () => onChange(inp.checked));
    const sp = document.createElement("span");
    sp.textContent = labelText;
    lbl.appendChild(inp);
    lbl.appendChild(sp);
    return lbl;
  }

  function isLibFiltered() {
    const f = state.libFilters;
    return (
      f.audioOnly ||
      f.mediaOnly ||
      f.customizableOnly ||
      f.hideAnime ||
      f.types.size < WE_TYPES.length ||
      f.ratings.size < WE_RATINGS.length ||
      f.tags.size > 0
    );
  }

  function isWsFiltered() {
    const f = state.workshop.filters;
    return (
      f.approved ||
      f.audio ||
      f.customizable ||
      f.hideAnime ||
      f.types.size > 0 ||
      f.rating !== "Everyone" ||
      Boolean(f.resolution) ||
      f.genres.size > 0
    );
  }

  function updateFilterBadges() {
    const libBtn = document.getElementById("btn-lib-filters");
    const libLbl = document.getElementById("lib-filter-label");
    const lf = isLibFiltered();
    libBtn.classList.toggle("is-filtered", lf);
    libLbl.textContent = lf ? "Filter Results (Filtered)" : "Filter Results";

    const wsBtn = document.getElementById("btn-ws-filters");
    const wsLbl = document.getElementById("ws-filter-label");
    const wf = isWsFiltered();
    wsBtn.classList.toggle("is-filtered", wf);
    wsLbl.textContent = wf ? "Filter Results (Filtered)" : "Filter Results";
  }

  function fetchWorkshop(pageNum) {
    state.workshop.loading = true;
    state.workshop.error = null;
    renderWorkshop();

    const f = state.workshop.filters;
    const extraTags = [];
    if (f.approved) extraTags.push("Approved");
    if (f.audio) extraTags.push("Audio Responsive");
    if (f.customizable) extraTags.push("Customizable");
    if (f.resolution) extraTags.push(f.resolution);
    for (const g of f.genres) {
      if (!(f.hideAnime && g.toLowerCase() === "anime")) extraTags.push(g);
    }

    const typeArr = [...f.types];
    const primaryType = typeArr.length === 1 ? typeArr[0] : "";
    if (typeArr.length > 1) {
      for (const t of typeArr) extraTags.push(t);
    }

    post({
      cmd: "fetchWorkshop",
      query: {
        sort: document.getElementById("ws-sort").value || "trend",
        search: document.getElementById("ws-search-input").value.trim(),
        wallpaperType: primaryType,
        ageRating: f.rating || "Everyone",
        requiredTags: extraTags,
        hideAnime: Boolean(f.hideAnime),
        page: Math.max(1, pageNum || 1),
      },
    });
  }

  function selectedWallpaper() {
    return state.library.find((w) => w.key === state.selectedKey) || null;
  }

  function resetDraftFromSelected() {
    const wp = selectedWallpaper();
    state.draftProps = wp ? { ...(wp.overrides || {}) } : {};
  }

  function renderAll() {
    renderUpdateBanner();
    renderNavCounts();
    renderTopLiveStatus();
    renderGrid();
    renderInspector();
    renderDiscover();
    renderDisplays();
    renderSettings();
    renderStatusbar();
    updateFilterBadges();
  }

  function renderUpdateNotesHtml(rawNotes) {
    const lines = String(rawNotes || "")
      .split(/\r?\n/)
      .map((l) => l.trim())
      .filter((l) => l.length > 0 && !l.startsWith("**Full Changelog**"));
    if (lines.length === 0) {
      return "<ul><li>Performance improvements, compatibility fixes, and visual parity updates.</li></ul>";
    }
    const items = [];
    for (const raw of lines) {
      const cleaned = raw
        .replace(/^#+\s*/, "")
        .replace(/^[-*•]\s*/, "")
        .replace(/\*\*([^*]+)\*\*/g, "$1")
        .replace(/`([^`]+)`/g, "$1")
        .trim();
      if (!cleaned) continue;
      items.push(cleaned);
    }
    const ul = document.createElement("ul");
    for (const item of items.slice(0, 10)) {
      const li = document.createElement("li");
      li.textContent = item;
      ul.appendChild(li);
    }
    return ul;
  }

  function renderUpdateBanner() {
    const headerBtn = document.getElementById("btn-header-update");
    const headerLabel = document.getElementById("header-update-label");
    const modal = document.getElementById("update-modal");
    const upd = state.updateInfo;
    const prog = state.updateProgress;
    const hasUpdate = Boolean(upd && upd.updateAvailable);

    if (!hasUpdate) {
      headerBtn.hidden = true;
      modal.hidden = true;
      return;
    }

    const latestVer = upd.latestVersion || "New Version";
    const isBusy = Boolean(
      prog && (prog.stage === "connecting" || prog.stage === "downloading" || prog.stage === "verifying")
    );
    const isDone = Boolean(prog && prog.stage === "launching");
    const isErr = Boolean(prog && prog.stage === "error");

    headerBtn.hidden = false;
    if (isBusy) {
      headerLabel.textContent = prog.percent > 0 ? `Downloading ${prog.percent}%` : "Updating…";
    } else if (isDone) {
      headerLabel.textContent = "Installer Ready";
    } else {
      headerLabel.textContent = `Update ${latestVer}`;
    }

    modal.hidden = !state.updateModalOpen;
    if (!state.updateModalOpen) return;

    document.getElementById("upd-cur-ver").textContent = `v${state.appVersion}`;
    document.getElementById("upd-new-ver").textContent = latestVer;
    const sizeEl = document.getElementById("upd-size-pill");
    if (upd.msiSizeBytes && upd.msiSizeBytes > 0) {
      sizeEl.hidden = false;
      sizeEl.textContent = formatBytes(upd.msiSizeBytes);
    } else {
      sizeEl.hidden = true;
    }

    const notesBox = document.getElementById("upd-notes-box");
    notesBox.innerHTML = "";
    const rendered = renderUpdateNotesHtml(upd.releaseNotes);
    if (typeof rendered === "string") {
      notesBox.innerHTML = rendered;
    } else {
      notesBox.appendChild(rendered);
    }

    const progCard = document.getElementById("upd-progress-card");
    const errBox = document.getElementById("upd-error-box");
    const installBtn = document.getElementById("btn-update-install");
    const dismissBtn = document.getElementById("btn-update-dismiss");

    if (isErr) {
      progCard.hidden = true;
      errBox.hidden = false;
      errBox.textContent = prog.message || "Failed to download the update installer.";
      installBtn.disabled = false;
      installBtn.textContent = "Retry Download";
      dismissBtn.textContent = "Later";
    } else if (isBusy || isDone) {
      errBox.hidden = true;
      progCard.hidden = false;
      const pct = Math.max(0, Math.min(100, Number(prog.percent || 0)));
      const fill = document.getElementById("upd-progress-fill");
      const isIndet = prog.stage === "connecting" || (prog.stage === "downloading" && !prog.totalBytes);
      fill.classList.toggle("is-indeterminate", isIndet);
      fill.style.width = `${pct}%`;

      document.getElementById("upd-progress-stage").textContent = prog.message || "Downloading…";
      document.getElementById("upd-progress-pct").textContent = isIndet ? "…" : `${pct}%`;
      const bytesText = prog.totalBytes > 0
        ? `${formatBytes(prog.downloadedBytes)} / ${formatBytes(prog.totalBytes)}`
        : (prog.downloadedBytes > 0 ? `${formatBytes(prog.downloadedBytes)} downloaded` : "Connecting…");
      document.getElementById("upd-progress-bytes").textContent = bytesText;
      document.getElementById("upd-progress-hint").textContent = isDone
        ? "Setup Wizard launched"
        : (upd.msiName || "Verified MSI installer");

      installBtn.disabled = true;
      installBtn.textContent = isDone ? "Installer Launched" : `Downloading ${pct}%…`;
      dismissBtn.textContent = isDone ? "Close" : "Hide";
    } else {
      errBox.hidden = true;
      progCard.hidden = true;
      installBtn.disabled = false;
      installBtn.textContent = upd.msiUrl ? "Download & Install" : "Open Download Page";
      dismissBtn.textContent = "Later";
    }
  }

  function setDiscoverSource(src) {
    state.discoverSource = src === "workshop" ? "workshop" : "free";
    document.querySelectorAll("#discover-source-pivot .win-seg").forEach((b) => {
      b.classList.toggle("is-active", b.dataset.discoverSrc === state.discoverSource);
    });
    const isWs = state.discoverSource === "workshop";
    document.getElementById("ws-search-wrap").hidden = !isWs;
    document.getElementById("ws-btn-search").hidden = !isWs;
    document.getElementById("btn-ws-filters").hidden = !isWs;
    document.getElementById("ws-sort").hidden = !isWs;
    document.getElementById("ws-pager").hidden = !isWs;
    document.getElementById("discover-free-note").hidden = isWs;
    document.getElementById("ws-we-notice").hidden = !(isWs && !state.weInstalled);
    const drawer = document.getElementById("ws-filter-drawer");
    if (!isWs) {
      drawer.hidden = true;
    } else {
      const btn = document.getElementById("btn-ws-filters");
      drawer.hidden = !btn.classList.contains("is-open");
      if (!state.workshop.loaded && !state.workshop.loading) {
        fetchWorkshop(1);
      }
    }
    renderDiscover();
  }

  function renderDiscover() {
    if (state.discoverSource === "free") {
      renderFreeCatalog();
    } else {
      renderWorkshop();
    }
  }

  function renderFreeCatalog() {
    const grid = document.getElementById("ws-grid");
    const loading = document.getElementById("ws-loading");
    const empty = document.getElementById("ws-empty");
    loading.hidden = true;
    grid.innerHTML = "";
    empty.hidden = state.catalog.length > 0;

    const frag = document.createDocumentFragment();
    for (const item of state.catalog) {
      const card = document.createElement("div");
      card.className = "wp-card";
      if (item.id === state.catalogSelectedId) card.classList.add("is-selected");
      card.tabIndex = 0;

      const img = document.createElement("img");
      img.className = "wp-card-img";
      img.src = item.previewDataUri;
      img.alt = item.title;
      card.appendChild(img);

      const footer = document.createElement("div");
      footer.className = "wp-card-footer";
      if (item.installed) {
        const dot = document.createElement("span");
        dot.className = "card-live-dot";
        dot.title = "Installed in library";
        footer.appendChild(dot);
      }
      const t = document.createElement("div");
      t.className = "wp-card-title";
      t.textContent = item.title;
      footer.appendChild(t);
      card.appendChild(footer);

      card.addEventListener("click", () => {
        state.catalogSelectedId = item.id;
        renderFreeCatalog();
      });
      card.addEventListener("dblclick", () => {
        state.catalogSelectedId = item.id;
        post({ cmd: "installCatalogItem", id: item.id, apply: true });
      });

      frag.appendChild(card);
    }
    grid.appendChild(frag);
    renderFreeCatalogInspector();
  }

  function renderFreeCatalogInspector() {
    const empty = document.getElementById("ws-insp-empty");
    const body = document.getElementById("ws-insp-body");
    const item = state.catalog.find((c) => c.id === state.catalogSelectedId);
    if (!item) {
      empty.hidden = false;
      body.hidden = true;
      return;
    }
    empty.hidden = true;
    body.hidden = false;

    const img = document.getElementById("ws-insp-preview");
    if (img.src !== item.previewDataUri) img.src = item.previewDataUri;
    img.alt = item.title;
    document.getElementById("ws-insp-title").textContent = item.title;
    document.getElementById("ws-insp-type").textContent = item.wallpaperType;
    const resEl = document.getElementById("ws-insp-res");
    resEl.hidden = false;
    resEl.textContent = "Free · MIT";
    document.getElementById("ws-insp-size").textContent = item.audioReactive ? "Audio Reactive" : "Interactive";
    document.getElementById("ws-insp-subs").textContent = item.installed ? "Installed" : "Ready";
    document.getElementById("ws-insp-desc").textContent = item.description || "";
    document.getElementById("ws-insp-id").textContent = `Catalog ID: ${item.id}`;

    const tagsEl = document.getElementById("ws-insp-tags");
    tagsEl.innerHTML = "";
    for (const tag of item.tags || []) {
      const chip = document.createElement("span");
      chip.className = "meta-chip";
      chip.textContent = tag;
      tagsEl.appendChild(chip);
    }

    const subBtn = document.getElementById("ws-btn-subscribe");
    const browserBtn = document.getElementById("ws-btn-browser");
    const dlBtn = document.getElementById("ws-btn-steam-downloads");
    const hint = document.getElementById("ws-insp-hint");
    browserBtn.hidden = true;
    if (dlBtn) dlBtn.hidden = true;
    if (item.installed) {
      subBtn.textContent = "Apply Wallpaper";
      hint.textContent = "Installed locally — customizable colors & controls are available in Installed.";
    } else {
      subBtn.textContent = "Install & Apply";
      hint.textContent = "Installs instantly into your library with 1 click — no Steam or Wallpaper Engine required.";
    }
  }

  function renderNavCounts() {
    document.getElementById("nav-count").textContent = String(state.library.length);
    const favCount = state.library.filter((w) => w.isFavorite).length;
    document.getElementById("nav-fav-count").textContent = String(favCount);
  }

  function renderTopLiveStatus() {
    const dot = document.getElementById("status-dot");
    const title = document.getElementById("live-title");
    const meta = document.getElementById("live-meta");
    const btnPause = document.getElementById("btn-pause");
    const btnMute = document.getElementById("btn-mute");
    const btnReload = document.getElementById("btn-reload");
    const iconPause = document.getElementById("icon-pause");

    dot.className = `status-dot is-${state.status.state || "stopped"}`;
    const hasActive = Boolean(state.status.activePath);
    const ramText = state.status.memoryMb != null ? `${state.status.memoryMb.toFixed(1)} MB` : "0 MB";

    if (state.status.state === "running") {
      title.textContent = state.status.activeTitle || "Active Wallpaper";
      meta.textContent = ramText;
    } else if (state.status.state === "paused") {
      title.textContent = state.status.activeTitle || "Wallpaper";
      meta.textContent = "Paused";
    } else if (state.status.state === "error") {
      title.textContent = "Worker error";
      meta.textContent = "ERR";
    } else {
      title.textContent = "No wallpaper";
      meta.textContent = "Idle";
    }

    btnPause.disabled = !hasActive;
    btnReload.disabled = !hasActive;
    btnPause.classList.toggle("is-active", Boolean(state.status.paused));
    btnMute.classList.toggle("is-active", Boolean(state.status.muted));

    if (state.status.paused) {
      iconPause.innerHTML = '<path d="M3.5 2L12 7L3.5 12V2Z"/>';
    } else {
      iconPause.innerHTML = '<rect x="3" y="2.2" width="2.8" height="9.6" rx="0.8"/><rect x="8.2" y="2.2" width="2.8" height="9.6" rx="0.8"/>';
    }
  }

  function getFilteredLibrary() {
    const q = state.search.trim().toLowerCase();
    const f = state.libFilters;
    const favoritesOnly = state.view === "favorites";
    const list = state.library.filter((w) => {
      if (favoritesOnly && !w.isFavorite) return false;
      if (f.audioOnly && !w.audioReactive) return false;
      if (f.mediaOnly && !w.mediaIntegration) return false;
      if (f.customizableOnly && (!w.properties || w.properties.length === 0)) return false;
      if (f.hideAnime && (w.tags || []).some((t) => String(t).toLowerCase() === "anime")) return false;
      if (f.types.size > 0 && !f.types.has(w.wallpaperType)) return false;
      if (f.ratings.size < WE_RATINGS.length) {
        const rating = w.contentRating || "Everyone";
        if (!f.ratings.has(rating)) return false;
      }
      if (f.tags.size > 0) {
        const wtags = (w.tags || []).map((t) => t.toLowerCase());
        const hit = [...f.tags].some((t) => wtags.includes(t.toLowerCase()));
        if (!hit) return false;
      }
      if (q) {
        const hay = `${w.title} ${w.id} ${w.wallpaperType} ${w.source} ${(w.tags || []).join(" ")}`.toLowerCase();
        if (!hay.includes(q)) return false;
      }
      return true;
    });

    list.sort((a, b) => {
      if (state.sortBy === "type") return a.wallpaperType.localeCompare(b.wallpaperType) || a.title.localeCompare(b.title);
      if (state.sortBy === "source") return a.source.localeCompare(b.source) || a.title.localeCompare(b.title);
      return a.title.localeCompare(b.title);
    });
    return list;
  }

  // Persistent DOM cache keyed by stable wallpaper key (`wp_<16-hex>`) so adding/updating
  // wallpapers while the app is open NEVER tears down, reloads, or scrambles existing thumbnails.
  const libraryCardCache = new Map();
  let hoveredAnimCard = null;
  let hoverAnimTimer = null;

  function stopHoverAnimation(card) {
    if (hoverAnimTimer) {
      clearTimeout(hoverAnimTimer);
      hoverAnimTimer = null;
    }
    const target = card || hoveredAnimCard;
    if (!target) return;
    const refs = target._refs;
    if (refs && refs.img && refs.thumbUrl && refs.img.src !== refs.thumbUrl) {
      refs.img.src = refs.thumbUrl;
    }
    if (hoveredAnimCard === target) hoveredAnimCard = null;
  }

  function updateCardSelection(prevKey, nextKey) {
    if (prevKey && prevKey !== nextKey) {
      const oldCard = libraryCardCache.get(prevKey);
      if (oldCard) oldCard.classList.remove("is-selected");
    }
    if (nextKey) {
      const newCard = libraryCardCache.get(nextKey);
      if (newCard) newCard.classList.add("is-selected");
    }
  }

  function createWallpaperCard(wp) {
    const card = document.createElement("div");
    card.className = "wp-card";
    card.dataset.wpKey = wp.key;
    card.tabIndex = 0;

    const mediaSlot = document.createElement("div");
    mediaSlot.className = "wp-card-media-slot";
    card.appendChild(mediaSlot);

    const favBtn = document.createElement("button");
    favBtn.className = "card-fav-btn";
    favBtn.innerHTML = '<svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4"><path d="M8 2.2L9.75 5.75L13.7 6.32L10.85 9.1L11.52 13.02L8 11.17L4.48 13.02L5.15 9.1L2.3 6.32L6.25 5.75L8 2.2Z" stroke-linejoin="round"/></svg>';
    favBtn.addEventListener("click", (e) => {
      e.stopPropagation();
      const cur = card._wpData;
      if (cur) post({ cmd: "toggleFavorite", path: cur.path });
    });
    card.appendChild(favBtn);

    const footer = document.createElement("div");
    footer.className = "wp-card-footer";
    const liveDot = document.createElement("span");
    liveDot.className = "card-live-dot";
    liveDot.hidden = true;
    footer.appendChild(liveDot);
    const titleEl = document.createElement("div");
    titleEl.className = "wp-card-title";
    footer.appendChild(titleEl);
    card.appendChild(footer);

    // Animate GIF previews ONLY on the single card currently hovered (after 140ms debounce
    // so rapid scrolling across 100+ cards never triggers unnecessary GIF decodes).
    card.addEventListener("mouseenter", () => {
      const cur = card._wpData;
      const refs = card._refs;
      if (!cur || !cur.previewIsAnimated || !cur.previewUrl || !refs || !refs.img) return;
      stopHoverAnimation();
      hoverAnimTimer = setTimeout(() => {
        hoverAnimTimer = null;
        if (card.matches(":hover") && card._refs && card._refs.img && cur.previewUrl) {
          hoveredAnimCard = card;
          card._refs.img.src = cur.previewUrl;
        }
      }, 140);
    });
    card.addEventListener("mouseleave", () => {
      if (hoverAnimTimer) {
        clearTimeout(hoverAnimTimer);
        hoverAnimTimer = null;
      }
      if (hoveredAnimCard === card) {
        stopHoverAnimation(card);
      }
    });

    card.addEventListener("click", () => {
      const cur = card._wpData;
      if (cur && state.selectedKey !== cur.key) {
        const prevKey = state.selectedKey;
        state.selectedKey = cur.key;
        resetDraftFromSelected();
        updateCardSelection(prevKey, cur.key);
        renderInspector();
      }
    });

    card.addEventListener("dblclick", () => {
      const cur = card._wpData;
      if (cur) {
        const prevKey = state.selectedKey;
        state.selectedKey = cur.key;
        updateCardSelection(prevKey, cur.key);
        applySelectedWallpaper(true);
      }
    });

    card.addEventListener("contextmenu", (e) => {
      const cur = card._wpData;
      if (!cur) return;
      e.preventDefault();
      e.stopPropagation();
      const prevKey = state.selectedKey;
      state.selectedKey = cur.key;
      state.ctxTargetKey = cur.key;
      resetDraftFromSelected();
      updateCardSelection(prevKey, cur.key);
      renderInspector();
      openContextMenu(e.clientX, e.clientY, cur);
    });

    card._refs = {
      mediaSlot,
      favBtn,
      liveDot,
      titleEl,
      img: null,
      thumbUrl: null,
      previewUrl: null,
      placeholderType: null,
    };
    return card;
  }

  function syncWallpaperCard(card, wp, activeNorm) {
    card._wpData = wp;
    const { mediaSlot, favBtn, liveDot, titleEl } = card._refs;
    card.classList.toggle("is-selected", wp.key === state.selectedKey);

    const staticUrl = wp.previewThumbUrl || wp.previewUrl || null;
    if (staticUrl) {
      if (card._refs.thumbUrl !== staticUrl) {
        if (hoveredAnimCard === card) stopHoverAnimation(card);
        mediaSlot.innerHTML = "";
        const img = document.createElement("img");
        img.className = "wp-card-img";
        img.loading = "lazy";
        img.decoding = "async";
        img.alt = wp.title;
        img.addEventListener("error", () => {
          if (!img.dataset.retried) {
            img.dataset.retried = "1";
            setTimeout(() => {
              if (card._refs.thumbUrl === staticUrl) {
                const sep = staticUrl.includes("?") ? "&" : "?";
                img.src = `${staticUrl}${sep}r=${Date.now()}`;
              }
            }, 1200);
          }
        });
        img.src = staticUrl;
        mediaSlot.appendChild(img);
        card._refs.img = img;
        card._refs.thumbUrl = staticUrl;
        card._refs.previewUrl = wp.previewUrl || null;
        card._refs.placeholderType = null;
      } else {
        card._refs.previewUrl = wp.previewUrl || null;
      }
    } else if (card._refs.placeholderType !== wp.wallpaperType || card._refs.thumbUrl !== null) {
      if (hoveredAnimCard === card) stopHoverAnimation(card);
      mediaSlot.innerHTML = "";
      const ph = document.createElement("div");
      ph.className = "wp-card-placeholder";
      ph.textContent = wp.wallpaperType;
      mediaSlot.appendChild(ph);
      card._refs.img = null;
      card._refs.thumbUrl = null;
      card._refs.previewUrl = null;
      card._refs.placeholderType = wp.wallpaperType;
    }

    favBtn.classList.toggle("is-fav", Boolean(wp.isFavorite));
    favBtn.title = wp.isFavorite ? "Remove from Favorites" : "Add to Favorites";

    const isLive = Boolean(activeNorm && wp.normKey === activeNorm && state.status.state !== "stopped");
    liveDot.hidden = !isLive;
    liveDot.className = "card-live-dot" + (state.status.paused ? " is-paused" : "");
    if (titleEl.textContent !== wp.title) {
      titleEl.textContent = wp.title;
    }
  }

  function renderGrid() {
    const grid = document.getElementById("wallpaper-grid");
    const empty = document.getElementById("empty-state");
    const emptyTitle = document.getElementById("empty-title");
    const emptySub = document.getElementById("empty-sub");
    const items = getFilteredLibrary();
    const activeNorm = normPath(state.status.activePath);

    grid.className = `wallpaper-grid is-${state.density}`;
    empty.hidden = items.length > 0;
    if (items.length === 0) {
      if (state.view === "favorites") {
        emptyTitle.textContent = "No favorite wallpapers yet";
        emptySub.textContent = "Hover any wallpaper tile and click the star icon to pin favorites.";
      } else {
        emptyTitle.textContent = "No wallpapers match this filter";
        emptySub.textContent = "Adjust your search or Filter Results settings.";
      }
    }

    // Prune cache entries for wallpapers removed from the library entirely.
    const allLibraryKeys = new Set(state.library.map((w) => w.key));
    for (const cachedKey of [...libraryCardCache.keys()]) {
      if (!allLibraryKeys.has(cachedKey)) {
        const el = libraryCardCache.get(cachedKey);
        if (el && el.parentNode === grid) grid.removeChild(el);
        libraryCardCache.delete(cachedKey);
      }
    }

    // Reconcile visible cards in exact sorted order without recreating existing <img> nodes.
    const visibleKeys = new Set(items.map((w) => w.key));
    for (let child = grid.firstElementChild; child; ) {
      const next = child.nextElementSibling;
      if (!visibleKeys.has(child.dataset.wpKey)) {
        grid.removeChild(child);
      }
      child = next;
    }

    let cursor = grid.firstElementChild;
    for (const wp of items) {
      let card = libraryCardCache.get(wp.key);
      if (!card) {
        card = createWallpaperCard(wp);
        libraryCardCache.set(wp.key, card);
      }
      syncWallpaperCard(card, wp, activeNorm);
      if (card === cursor) {
        cursor = cursor.nextElementSibling;
      } else {
        grid.insertBefore(card, cursor);
      }
    }
  }

  function renderWorkshop() {
    const loading = document.getElementById("ws-loading");
    const grid = document.getElementById("ws-grid");
    const empty = document.getElementById("ws-empty");
    const emptyTitle = document.getElementById("ws-empty-title");
    const emptySub = document.getElementById("ws-empty-sub");
    const ws = state.workshop;

    loading.hidden = !ws.loading;
    document.getElementById("ws-prev").disabled = ws.loading || ws.page <= 1;
    document.getElementById("ws-next").disabled = ws.loading || ws.page >= ws.totalPages;
    document.getElementById("ws-page-label").textContent =
      ws.totalCount > 0
        ? `Page ${ws.page} / ${Math.min(ws.totalPages, 999)} (${formatCount(ws.totalCount)})`
        : `Page ${ws.page}`;

    grid.innerHTML = "";
    if (ws.loading) {
      empty.hidden = true;
      renderWorkshopInspector();
      return;
    }

    if (ws.error) {
      empty.hidden = false;
      emptyTitle.textContent = "Could not load Steam Workshop";
      emptySub.textContent = ws.error;
      renderWorkshopInspector();
      return;
    }

    empty.hidden = ws.items.length > 0;
    if (ws.items.length === 0) {
      emptyTitle.textContent = "No matching Workshop wallpapers";
      emptySub.textContent = "Try broadening your search keyword or resetting filters.";
    }

    const frag = document.createDocumentFragment();
    for (const item of ws.items) {
      const card = document.createElement("div");
      card.className = "wp-card";
      if (item.id === ws.selectedId) card.classList.add("is-selected");
      card.tabIndex = 0;

      if (item.previewUrl) {
        const img = document.createElement("img");
        img.className = "wp-card-img";
        img.loading = "lazy";
        img.decoding = "async";
        img.src = item.previewUrl;
        img.alt = item.title;
        card.appendChild(img);
      } else {
        const ph = document.createElement("div");
        ph.className = "wp-card-placeholder";
        ph.textContent = item.wallpaperType;
        card.appendChild(ph);
      }

      const footer = document.createElement("div");
      footer.className = "wp-card-footer";
      if (item.installed) {
        const dot = document.createElement("span");
        dot.className = "card-live-dot";
        dot.title = "Installed in library";
        footer.appendChild(dot);
      }
      const t = document.createElement("div");
      t.className = "wp-card-title";
      t.textContent = item.title;
      footer.appendChild(t);
      card.appendChild(footer);

      card.addEventListener("click", () => {
        if (ws.selectedId !== item.id) {
          ws.selectedId = item.id;
          for (const el of grid.children) {
            el.classList.toggle("is-selected", el === card);
          }
          renderWorkshopInspector();
        }
      });

      card.addEventListener("dblclick", () => {
        ws.selectedId = item.id;
        triggerWorkshopPrimaryAction(item);
      });

      frag.appendChild(card);
    }
    grid.appendChild(frag);
    renderWorkshopInspector();
  }

  function renderWorkshopInspector() {
    const empty = document.getElementById("ws-insp-empty");
    const body = document.getElementById("ws-insp-body");
    const item = state.workshop.items.find((i) => i.id === state.workshop.selectedId);

    if (!item) {
      empty.hidden = false;
      body.hidden = true;
      return;
    }

    empty.hidden = true;
    body.hidden = false;

    const img = document.getElementById("ws-insp-preview");
    if (img.src !== item.previewUrl) img.src = item.previewUrl;
    img.alt = item.title;
    document.getElementById("ws-insp-title").textContent = item.title;
    document.getElementById("ws-insp-type").textContent = item.wallpaperType;
    const resEl = document.getElementById("ws-insp-res");
    if (item.resolution) {
      resEl.hidden = false;
      resEl.textContent = item.resolution;
    } else {
      resEl.hidden = true;
    }
    document.getElementById("ws-insp-size").textContent = formatBytes(item.fileSizeBytes);
    document.getElementById("ws-insp-subs").textContent = `${formatCount(item.subscriptions)} subs`;
    document.getElementById("ws-insp-desc").textContent = item.description || "";
    document.getElementById("ws-insp-id").textContent = `Workshop ID: ${item.id}`;

    const tagsEl = document.getElementById("ws-insp-tags");
    tagsEl.innerHTML = "";
    for (const tag of item.tags || []) {
      const chip = document.createElement("span");
      chip.className = "meta-chip";
      chip.textContent = tag;
      tagsEl.appendChild(chip);
    }

    const subBtn = document.getElementById("ws-btn-subscribe");
    const browserBtn = document.getElementById("ws-btn-browser");
    const dlBtn = document.getElementById("ws-btn-steam-downloads");
    const hint = document.getElementById("ws-insp-hint");
    browserBtn.hidden = false;
    if (dlBtn) dlBtn.hidden = !state.weInstalled;
    if (item.installed) {
      subBtn.textContent = "Apply Installed Wallpaper";
      hint.textContent = "Already downloaded in your local Steam Workshop library.";
    } else if (!state.weInstalled) {
      subBtn.textContent = "Open in Steam";
      hint.textContent = "Steam requires owning Wallpaper Engine to subscribe to Workshop items. Try the Free Catalog tab for instant 1-click wallpapers.";
    } else {
      subBtn.textContent = "Subscribe in Steam";
      hint.textContent = "Opens in your Steam client (or use Browser). Once subscribed, frame-rust detects the Steam download and adds it to Installed automatically.";
    }
  }

  function triggerWorkshopPrimaryAction(item) {
    if (!item) return;
    if (item.installed) {
      const local = state.library.find((w) => w.id === item.id);
      if (local) {
        state.selectedKey = local.key;
        post({
          cmd: "applyWallpaper",
          path: local.path,
          title: local.title,
          monitor_key: "default",
          save_default: true,
        });
        return;
      }
    }
    post({ cmd: "openSteamWorkshop", id: item.id });
  }

  function openContextMenu(x, y, wp) {
    closeImportMenu();
    const menu = document.getElementById("ctx-menu");
    document.getElementById("ctx-fav-label").textContent = wp.isFavorite
      ? "Remove from Favorites"
      : "Add to Favorites";
    document.getElementById("ctx-remove-btn").hidden = !wp.isImported;
    menu.hidden = false;
    const mw = menu.offsetWidth || 200;
    const mh = menu.offsetHeight || 190;
    menu.style.left = `${Math.max(6, Math.min(x, window.innerWidth - mw - 8))}px`;
    menu.style.top = `${Math.max(6, Math.min(y, window.innerHeight - mh - 8))}px`;
  }

  function closeContextMenu() {
    document.getElementById("ctx-menu").hidden = true;
    state.ctxTargetKey = null;
  }

  function closeImportMenu() {
    document.getElementById("import-menu").hidden = true;
  }

  function renderInspector() {
    const empty = document.getElementById("inspector-empty");
    const body = document.getElementById("inspector-body");
    const wp = selectedWallpaper();

    if (!wp) {
      empty.hidden = false;
      body.hidden = true;
      return;
    }

    empty.hidden = true;
    body.hidden = false;

    const img = document.getElementById("insp-preview");
    const fb = document.getElementById("insp-preview-fallback");
    if (wp.previewUrl) {
      img.hidden = false;
      fb.hidden = true;
      if (img.src !== wp.previewUrl) img.src = wp.previewUrl;
      img.alt = wp.title;
    } else {
      img.hidden = true;
      fb.hidden = false;
    }

    document.getElementById("btn-insp-fav").classList.toggle("is-fav", Boolean(wp.isFavorite));
    document.getElementById("insp-title").textContent = wp.title;
    document.getElementById("insp-type").textContent = wp.wallpaperType;
    document.getElementById("insp-source").textContent = wp.source;
    document.getElementById("insp-id").textContent = wp.id;
    document.getElementById("insp-audio-badge").hidden = !wp.audioReactive;
    document.getElementById("insp-media-badge").hidden = !wp.mediaIntegration;

    const monSel = document.getElementById("insp-monitor");
    const prevMon = monSel.value || "default";
    monSel.innerHTML = "";
    const allOpt = document.createElement("option");
    allOpt.value = "default";
    allOpt.textContent = "All Displays (Default)";
    monSel.appendChild(allOpt);
    for (const m of state.monitors) {
      const opt = document.createElement("option");
      opt.value = m.deviceName;
      opt.textContent = `${m.label}${m.isPrimary ? " (Primary)" : ""} · ${m.width}×${m.height}`;
      monSel.appendChild(opt);
    }
    monSel.value = [...monSel.options].some((o) => o.value === prevMon) ? prevMon : "default";

    const activeNorm = normPath(state.status.activePath);
    const isRunningThis = activeNorm && activeNorm === wp.normKey && state.status.state !== "stopped";
    document.getElementById("btn-apply").textContent = isRunningThis ? "Re-apply Wallpaper" : "Apply Wallpaper";
    document.getElementById("btn-stop").disabled = state.status.state === "stopped";

    renderWallpaperAudioControl(wp);
    renderPropertiesEditor(wp);
  }

  function renderWallpaperAudioControl(wp) {
    const card = document.getElementById("wp-audio-card");
    const supportsAudio = wp.wallpaperType === "Scene" || wp.wallpaperType === "Video" || wp.wallpaperType === "Web";
    card.hidden = !supportsAudio;
    if (!supportsAudio) return;

    const enabledInp = document.getElementById("wp-audio-enabled");
    const subEl = document.getElementById("wp-audio-sub");
    const volRow = document.getElementById("wp-audio-vol-row");
    const volInp = document.getElementById("wp-audio-vol");
    const volVal = document.getElementById("wp-audio-vol-val");

    const globalMuted = Boolean(state.settings && state.settings.muted);
    const isEnabled = !wp.audioMuted;
    const effectiveVol = wp.audioVolume != null
      ? Number(wp.audioVolume)
      : Number((state.settings && state.settings.masterVolume != null) ? state.settings.masterVolume : 100);

    enabledInp.checked = isEnabled;
    volInp.value = String(effectiveVol);
    volVal.textContent = `${effectiveVol}%`;
    updateSliderFill(volInp);
    volRow.classList.toggle("is-muted-row", !isEnabled);

    if (wp.audioMuted) {
      subEl.textContent = "Muted for this wallpaper";
    } else if (globalMuted) {
      subEl.textContent = "Global audio is muted in toolbar";
    } else if (wp.audioVolume != null) {
      subEl.textContent = `Custom wallpaper volume (${effectiveVol}%)`;
    } else {
      subEl.textContent = "Enable music & sound effects";
    }
  }

  function renderPropertiesEditor(wp) {
    const list = document.getElementById("props-list");
    const countEl = document.getElementById("props-count");
    const footer = document.getElementById("props-footer");
    list.innerHTML = "";

    const editableProps = wp.properties.filter((p) => p.propType !== "text");
    countEl.textContent = editableProps.length > 0 ? `${editableProps.length} items` : "";

    if (wp.properties.length === 0) {
      const msg = document.createElement("div");
      msg.className = "prop-empty";
      msg.textContent = "No user-configurable properties for this wallpaper.";
      list.appendChild(msg);
      footer.hidden = true;
      return;
    }

    footer.hidden = editableProps.length === 0;

    for (const prop of wp.properties) {
      if (prop.propType === "text") {
        const h = document.createElement("div");
        h.className = "prop-heading";
        h.textContent = prop.label;
        list.appendChild(h);
        continue;
      }

      const currentVal = Object.prototype.hasOwnProperty.call(state.draftProps, prop.key)
        ? state.draftProps[prop.key]
        : prop.defaultValue;

      const row = document.createElement("div");
      row.className = "prop-row";

      const lbl = document.createElement("div");
      lbl.className = "prop-label";
      lbl.textContent = prop.label;
      lbl.title = prop.key;
      row.appendChild(lbl);

      if (prop.propType === "bool") {
        const sw = document.createElement("label");
        sw.className = "win-toggle";
        const inp = document.createElement("input");
        inp.type = "checkbox";
        inp.checked = Boolean(currentVal);
        inp.addEventListener("change", () => { state.draftProps[prop.key] = inp.checked; });
        const sl = document.createElement("span");
        sl.className = "win-toggle-track";
        sw.appendChild(inp);
        sw.appendChild(sl);
        row.appendChild(sw);
      } else if (prop.propType === "slider") {
        row.classList.add("is-stacked");
        const wrap = document.createElement("div");
        wrap.className = "prop-slider-wrap";
        const inp = document.createElement("input");
        inp.type = "range";
        inp.className = "win-slider";
        inp.min = prop.min != null ? String(prop.min) : "0";
        inp.max = prop.max != null ? String(prop.max) : "100";
        inp.step = prop.step != null ? String(prop.step) : "1";
        const num = Number(currentVal != null ? currentVal : (prop.min || 0));
        inp.value = String(Number.isNaN(num) ? 0 : num);
        updateSliderFill(inp);

        const readout = document.createElement("span");
        readout.className = "mono-val";
        readout.textContent = formatNum(Number(inp.value));

        inp.addEventListener("input", () => {
          const v = Number(inp.value);
          state.draftProps[prop.key] = v;
          readout.textContent = formatNum(v);
          updateSliderFill(inp);
        });
        wrap.appendChild(inp);
        wrap.appendChild(readout);
        row.appendChild(wrap);
      } else if (prop.propType === "color") {
        const wrap = document.createElement("div");
        wrap.className = "color-ctrl";
        const hex = weColorToHex(String(currentVal || "1 1 1"));
        const inp = document.createElement("input");
        inp.type = "color";
        inp.value = hex;
        const code = document.createElement("span");
        code.className = "mono-val";
        code.textContent = hex.toUpperCase();
        inp.addEventListener("input", () => {
          code.textContent = inp.value.toUpperCase();
          state.draftProps[prop.key] = hexToWeColor(inp.value);
        });
        wrap.appendChild(inp);
        wrap.appendChild(code);
        row.appendChild(wrap);
      } else if (prop.propType === "combo") {
        row.classList.add("is-stacked");
        const sel = document.createElement("select");
        sel.className = "win-select";
        for (const opt of prop.options) {
          const el = document.createElement("option");
          el.value = JSON.stringify(opt.value);
          el.textContent = opt.label;
          if (String(opt.value) === String(currentVal)) el.selected = true;
          sel.appendChild(el);
        }
        sel.addEventListener("change", () => {
          try { state.draftProps[prop.key] = JSON.parse(sel.value); }
          catch { state.draftProps[prop.key] = sel.value; }
        });
        row.appendChild(sel);
      } else {
        row.classList.add("is-stacked");
        const inp = document.createElement("input");
        inp.type = "text";
        inp.className = "win-input";
        inp.value = currentVal != null ? String(currentVal) : "";
        inp.addEventListener("input", () => { state.draftProps[prop.key] = inp.value; });
        row.appendChild(inp);
      }

      list.appendChild(row);
    }
  }

  function formatNum(v) { return Number.isInteger(v) ? String(v) : v.toFixed(2); }

  function renderDisplays() {
    const canvas = document.getElementById("monitor-canvas");
    const list = document.getElementById("displays-list");
    canvas.innerHTML = "";
    list.innerHTML = "";
    if (state.monitors.length === 0) return;

    let minX = Infinity, minY = Infinity, maxX = -Infinity, maxY = -Infinity;
    for (const m of state.monitors) {
      minX = Math.min(minX, m.x);
      minY = Math.min(minY, m.y);
      maxX = Math.max(maxX, m.x + m.width);
      maxY = Math.max(maxY, m.y + m.height);
    }
    const spanW = Math.max(1, maxX - minX);
    const spanH = Math.max(1, maxY - minY);
    const pad = 28;
    const cw = Math.max(300, canvas.clientWidth || 720) - pad * 2;
    const ch = Math.max(180, canvas.clientHeight || 290) - pad * 2;
    const scale = Math.min(cw / spanW, ch / spanH);
    const offsetX = pad + (cw - spanW * scale) * 0.5;
    const offsetY = pad + (ch - spanH * scale) * 0.5;

    for (const m of state.monitors) {
      const assignedNorm = normPath(m.assignedPath || state.status.activePath);
      const wp = state.library.find((w) => w.normKey === assignedNorm);

      const rect = document.createElement("div");
      rect.className = "monitor-rect" + (m.isPrimary ? " is-primary" : "");
      rect.style.left = `${Math.round(offsetX + (m.x - minX) * scale)}px`;
      rect.style.top = `${Math.round(offsetY + (m.y - minY) * scale)}px`;
      rect.style.width = `${Math.max(100, Math.round(m.width * scale))}px`;
      rect.style.height = `${Math.max(66, Math.round(m.height * scale))}px`;

      if (wp && wp.previewUrl) {
        const img = document.createElement("img");
        img.src = wp.previewUrl;
        img.alt = "";
        rect.appendChild(img);
      }

      const info = document.createElement("div");
      info.className = "monitor-rect-info";
      info.innerHTML = `<div class="monitor-rect-label">${m.label}${m.isPrimary ? " · Primary" : ""}</div>
        <div class="monitor-rect-res">${m.width}×${m.height} · ${m.dpiPercent}%</div>`;
      rect.appendChild(info);

      rect.addEventListener("click", () => {
        switchView("installed");
        const sel = document.getElementById("insp-monitor");
        if (sel) sel.value = m.deviceName;
      });
      canvas.appendChild(rect);

      const card = document.createElement("div");
      card.className = "display-info-card";
      card.innerHTML = `
        <div class="display-info-head">
          <strong>${m.label}${m.isPrimary ? " · Primary" : ""}</strong>
          <span class="meta-mono">${m.deviceName}</span>
        </div>
        <div class="display-kv"><span>Resolution</span><code>${m.width} × ${m.height}</code></div>
        <div class="display-kv"><span>Origin</span><code>(${m.x}, ${m.y})</code></div>
        <div class="display-kv"><span>DPI Scale</span><code>${m.dpiPercent}%</code></div>
        <div class="display-kv"><span>Wallpaper</span><code>${wp ? wp.title : (m.assignedPath || "None")}</code></div>
      `;
      list.appendChild(card);
    }
  }

  function renderSettings() {
    if (!state.settings) return;
    document.getElementById("settings-config-path").textContent = state.configPath;
    document.getElementById("set-fps").value = String(state.settings.targetFps);
    syncFpsPresetButtons(state.settings.targetFps);
    document.getElementById("set-gpu").value = state.settings.highPerfGpu ? "high" : "low";
    document.getElementById("set-pause-fs").checked = Boolean(state.settings.pauseOnFullscreen);
    document.getElementById("set-pause-max").checked = Boolean(state.settings.pauseOnMaximized);
    document.getElementById("set-pause-bat").checked = Boolean(state.settings.pauseOnBatterySaver);
    document.getElementById("set-playlist-interval").value = String(state.settings.playlistIntervalMinutes || 0);
    document.getElementById("set-playlist-fav").checked = Boolean(state.settings.playlistFavoritesOnly);
    document.getElementById("set-playlist-shuffle").checked = Boolean(state.settings.playlistShuffle);
    const volInp = document.getElementById("set-volume");
    volInp.value = String(state.settings.masterVolume);
    updateSliderFill(volInp);
    document.getElementById("set-volume-val").textContent = `${state.settings.masterVolume}%`;
    document.getElementById("set-muted").checked = Boolean(state.settings.muted);
    document.getElementById("set-close-tray").checked = Boolean(state.settings.closeToTray);
    document.getElementById("set-start-windows").checked = Boolean(state.settings.startWithWindows);
    document.getElementById("set-check-updates").checked = state.settings.checkForUpdates !== false;
    document.getElementById("set-we-assets").value = state.settings.weAssetsOverride || "";
    const updDesc = document.getElementById("update-status-desc");
    if (state.updateInfo && !state.updateInfo.error) {
      if (state.updateInfo.updateAvailable) {
        updDesc.textContent = `Current v${state.appVersion} · Update ${state.updateInfo.latestVersion} available`;
      } else {
        updDesc.textContent = `frame-rust v${state.appVersion} · Up to date`;
      }
    } else if (state.updateInfo && state.updateInfo.error) {
      updDesc.textContent = `frame-rust v${state.appVersion} · Check failed (offline or rate-limited)`;
    } else {
      updDesc.textContent = `frame-rust v${state.appVersion} · Queries GitHub Releases on startup`;
    }
    renderExtraDirs();
  }

  function syncFpsPresetButtons(fps) {
    document.querySelectorAll("#fps-presets .win-seg").forEach((b) => {
      b.classList.toggle("is-active", Number(b.dataset.fps) === Number(fps));
    });
  }

  function renderExtraDirs() {
    const ul = document.getElementById("dir-list");
    ul.innerHTML = "";
    if (state.extraDirsDraft.length === 0) {
      const li = document.createElement("li");
      li.className = "prop-empty";
      li.textContent = "No extra library folders added.";
      ul.appendChild(li);
      return;
    }
    state.extraDirsDraft.forEach((dir, idx) => {
      const li = document.createElement("li");
      li.className = "dir-item";
      const span = document.createElement("span");
      span.textContent = dir;
      const btn = document.createElement("button");
      btn.className = "dir-remove";
      btn.textContent = "×";
      btn.title = "Remove directory";
      btn.addEventListener("click", () => {
        state.extraDirsDraft.splice(idx, 1);
        renderExtraDirs();
      });
      li.appendChild(span);
      li.appendChild(btn);
      ul.appendChild(li);
    });
  }

  function renderStatusbar() {
    const el = document.getElementById("footer-summary");
    const ram = state.status.memoryMb != null ? ` · Worker ${state.status.memoryMb.toFixed(1)} MB` : "";
    const workers = state.status.workerCount > 1 ? ` (${state.status.workerCount} workers)` : "";
    el.textContent = `${state.library.length} installed · ${state.monitors.length} display(s)${ram}${workers}`;
  }

  function switchView(viewName) {
    state.view = viewName;
    document.querySelectorAll("[data-view]").forEach((t) => {
      const active = t.dataset.view === viewName;
      t.classList.toggle("is-active", active);
      t.setAttribute("aria-selected", active ? "true" : "false");
    });

    const isLib = viewName === "installed" || viewName === "favorites";
    document.getElementById("view-library").classList.toggle("is-active", isLib);
    document.getElementById("view-discover").classList.toggle("is-active", viewName === "discover");
    document.getElementById("view-displays").classList.toggle("is-active", viewName === "displays");
    document.getElementById("view-settings").classList.toggle("is-active", viewName === "settings");

    if (isLib) {
      renderGrid();
    } else if (viewName === "discover") {
      setDiscoverSource(state.discoverSource);
    } else if (viewName === "displays") {
      requestAnimationFrame(renderDisplays);
    }
  }

  function applySelectedWallpaper(saveDefault) {
    const wp = selectedWallpaper();
    if (!wp) return;
    const monitorKey = document.getElementById("insp-monitor").value || "default";
    post({
      cmd: "applyWallpaper",
      path: wp.path,
      title: wp.title,
      monitor_key: monitorKey,
      save_default: Boolean(saveDefault),
    });
  }

  function wireEvents() {
    buildFilterDrawers();

    window.addEventListener("contextmenu", (e) => {
      const tag = (e.target && e.target.tagName) ? e.target.tagName.toLowerCase() : "";
      if (tag !== "input" && tag !== "textarea") e.preventDefault();
      if (!e.target.closest(".wp-card")) closeContextMenu();
    });

    window.addEventListener("click", (e) => {
      if (!e.target.closest("#ctx-menu")) closeContextMenu();
      if (!e.target.closest(".import-wrap")) closeImportMenu();
    });

    // Installed Filter Results drawer toggle + checkboxes
    document.getElementById("btn-lib-filters").addEventListener("click", () => {
      const drawer = document.getElementById("lib-filter-drawer");
      const btn = document.getElementById("btn-lib-filters");
      drawer.hidden = !drawer.hidden;
      btn.classList.toggle("is-open", !drawer.hidden);
    });
    document.getElementById("lib-filter-reset").addEventListener("click", () => {
      state.libFilters = {
        audioOnly: false,
        mediaOnly: false,
        customizableOnly: false,
        hideAnime: false,
        types: new Set(WE_TYPES),
        ratings: new Set(WE_RATINGS),
        tags: new Set(),
      };
      document.getElementById("lib-f-audio").checked = false;
      document.getElementById("lib-f-media").checked = false;
      document.getElementById("lib-f-custom").checked = false;
      document.getElementById("lib-f-hide-anime").checked = false;
      buildFilterDrawers();
      updateFilterBadges();
      renderGrid();
    });
    document.getElementById("lib-f-audio").addEventListener("change", (e) => {
      state.libFilters.audioOnly = e.target.checked;
      updateFilterBadges();
      renderGrid();
    });
    document.getElementById("lib-f-media").addEventListener("change", (e) => {
      state.libFilters.mediaOnly = e.target.checked;
      updateFilterBadges();
      renderGrid();
    });
    document.getElementById("lib-f-custom").addEventListener("change", (e) => {
      state.libFilters.customizableOnly = e.target.checked;
      updateFilterBadges();
      renderGrid();
    });
    document.getElementById("lib-f-hide-anime").addEventListener("change", (e) => {
      state.libFilters.hideAnime = e.target.checked;
      updateFilterBadges();
      renderGrid();
    });
    document.getElementById("lib-tags-all").addEventListener("click", () => {
      state.libFilters.tags = new Set(WE_GENRES);
      buildFilterDrawers();
      updateFilterBadges();
      renderGrid();
    });
    document.getElementById("lib-tags-none").addEventListener("click", () => {
      state.libFilters.tags.clear();
      buildFilterDrawers();
      updateFilterBadges();
      renderGrid();
    });

    // Workshop Filter Results drawer toggle + checkboxes
    document.getElementById("btn-ws-filters").addEventListener("click", () => {
      const drawer = document.getElementById("ws-filter-drawer");
      const btn = document.getElementById("btn-ws-filters");
      drawer.hidden = !drawer.hidden;
      btn.classList.toggle("is-open", !drawer.hidden);
    });
    document.getElementById("ws-filter-reset").addEventListener("click", () => {
      state.workshop.filters = {
        approved: false,
        audio: false,
        customizable: false,
        hideAnime: false,
        types: new Set(),
        rating: "Everyone",
        resolution: "",
        genres: new Set(),
      };
      document.getElementById("ws-f-approved").checked = false;
      document.getElementById("ws-f-audio").checked = false;
      document.getElementById("ws-f-custom").checked = false;
      document.getElementById("ws-f-hide-anime").checked = false;
      document.getElementById("ws-search-input").value = "";
      document.getElementById("ws-search-clear").hidden = true;
      buildFilterDrawers();
      updateFilterBadges();
      fetchWorkshop(1);
    });
    document.getElementById("ws-f-approved").addEventListener("change", (e) => {
      state.workshop.filters.approved = e.target.checked;
      updateFilterBadges();
      fetchWorkshop(1);
    });
    document.getElementById("ws-f-audio").addEventListener("change", (e) => {
      state.workshop.filters.audio = e.target.checked;
      updateFilterBadges();
      fetchWorkshop(1);
    });
    document.getElementById("ws-f-custom").addEventListener("change", (e) => {
      state.workshop.filters.customizable = e.target.checked;
      updateFilterBadges();
      fetchWorkshop(1);
    });
    document.getElementById("ws-f-hide-anime").addEventListener("change", (e) => {
      state.workshop.filters.hideAnime = e.target.checked;
      if (e.target.checked && state.workshop.filters.genres.has("Anime")) {
        state.workshop.filters.genres.delete("Anime");
        buildFilterDrawers();
      }
      updateFilterBadges();
      fetchWorkshop(1);
    });
    document.getElementById("ws-tags-clear").addEventListener("click", () => {
      state.workshop.filters.genres.clear();
      buildFilterDrawers();
      updateFilterBadges();
      fetchWorkshop(1);
    });

    document.getElementById("btn-import").addEventListener("click", (e) => {
      e.stopPropagation();
      closeContextMenu();
      const menu = document.getElementById("import-menu");
      menu.hidden = !menu.hidden;
    });
    document.getElementById("btn-import-file").addEventListener("click", () => {
      closeImportMenu();
      post({ cmd: "importWallpaperFile" });
    });
    document.getElementById("btn-import-folder").addEventListener("click", () => {
      closeImportMenu();
      post({ cmd: "importWallpaperFolder" });
    });

    document.getElementById("ctx-menu").addEventListener("click", (e) => {
      const btn = e.target.closest("[data-action]");
      if (!btn) return;
      const wp = state.library.find((w) => w.key === state.ctxTargetKey) || selectedWallpaper();
      const action = btn.dataset.action;
      closeContextMenu();
      if (!wp) return;

      if (action === "apply") {
        state.selectedKey = wp.key;
        applySelectedWallpaper(true);
      } else if (action === "favorite") {
        post({ cmd: "toggleFavorite", path: wp.path });
      } else if (action === "openFolder") {
        post({ cmd: "openFolder", path: wp.path });
      } else if (action === "copyId") {
        if (navigator.clipboard && navigator.clipboard.writeText) {
          navigator.clipboard.writeText(wp.id).then(() => showToast("info", `Copied ID: ${wp.id}`));
        }
      } else if (action === "resetProps") {
        state.draftProps = {};
        post({ cmd: "resetWallpaperProperties", path: wp.path, apply_now: true });
      } else if (action === "removeImported") {
        post({ cmd: "removeImported", path: wp.path });
      }
    });

    document.querySelectorAll("[data-view]").forEach((tab) => {
      tab.addEventListener("click", () => switchView(tab.dataset.view));
    });

    const wsSearchInp = document.getElementById("ws-search-input");
    const wsSearchClear = document.getElementById("ws-search-clear");
    wsSearchInp.addEventListener("input", () => {
      wsSearchClear.hidden = wsSearchInp.value.length === 0;
    });
    wsSearchClear.addEventListener("click", () => {
      wsSearchInp.value = "";
      wsSearchClear.hidden = true;
      fetchWorkshop(1);
    });
    document.getElementById("ws-btn-search").addEventListener("click", () => fetchWorkshop(1));
    wsSearchInp.addEventListener("keydown", (e) => { if (e.key === "Enter") fetchWorkshop(1); });
    document.getElementById("ws-sort").addEventListener("change", () => fetchWorkshop(1));
    document.getElementById("ws-prev").addEventListener("click", () => {
      if (state.workshop.page > 1) fetchWorkshop(state.workshop.page - 1);
    });
    document.getElementById("ws-next").addEventListener("click", () => {
      if (state.workshop.page < state.workshop.totalPages) fetchWorkshop(state.workshop.page + 1);
    });
    document.getElementById("ws-btn-subscribe").addEventListener("click", () => {
      if (state.discoverSource === "free") {
        const item = state.catalog.find((c) => c.id === state.catalogSelectedId);
        if (item) post({ cmd: "installCatalogItem", id: item.id, apply: true });
        return;
      }
      const item = state.workshop.items.find((i) => i.id === state.workshop.selectedId);
      triggerWorkshopPrimaryAction(item);
    });

    document.getElementById("ws-btn-browser").addEventListener("click", () => {
      const item = state.workshop.items.find((i) => i.id === state.workshop.selectedId);
      if (item) post({ cmd: "openSteamWorkshopBrowser", id: item.id });
    });
    const wsDlBtn = document.getElementById("ws-btn-steam-downloads");
    if (wsDlBtn) {
      wsDlBtn.addEventListener("click", () => {
        post({ cmd: "openExternalUrl", url: "steam://open/downloads" });
      });
    }

    document.querySelectorAll("#discover-source-pivot .win-seg").forEach((btn) => {
      btn.addEventListener("click", () => setDiscoverSource(btn.dataset.discoverSrc));
    });
    document.getElementById("btn-switch-free-catalog").addEventListener("click", () => {
      setDiscoverSource("free");
    });

    document.getElementById("btn-header-update").addEventListener("click", () => {
      state.updateModalOpen = true;
      renderUpdateBanner();
    });
    document.getElementById("btn-upd-close").addEventListener("click", () => {
      state.updateModalOpen = false;
      renderUpdateBanner();
    });
    document.getElementById("update-modal").addEventListener("click", (e) => {
      if (e.target && e.target.id === "update-modal") {
        state.updateModalOpen = false;
        renderUpdateBanner();
      }
    });
    document.getElementById("btn-update-install").addEventListener("click", () => {
      if (!state.updateInfo) return;
      state.updateProgress = {
        stage: "connecting",
        percent: 0,
        downloadedBytes: 0,
        totalBytes: state.updateInfo.msiSizeBytes || 0,
        message: "Connecting to GitHub Releases…",
      };
      renderUpdateBanner();
      post({
        cmd: "installUpdate",
        msi_url: state.updateInfo.msiUrl || null,
        msi_name: state.updateInfo.msiName || null,
        release_url: state.updateInfo.releaseUrl || null,
      });
    });
    document.getElementById("btn-update-notes").addEventListener("click", () => {
      if (state.updateInfo && state.updateInfo.releaseUrl) {
        post({ cmd: "openExternalUrl", url: state.updateInfo.releaseUrl });
      }
    });
    document.getElementById("btn-update-dismiss").addEventListener("click", () => {
      state.updateModalOpen = false;
      renderUpdateBanner();
    });
    document.getElementById("btn-check-updates").addEventListener("click", () => {
      state.updateAutoPromptedVersion = null;
      state.updateProgress = null;
      post({ cmd: "checkForUpdates" });
    });
    document.getElementById("btn-open-logs").addEventListener("click", () => {
      post({ cmd: "openLogsFolder" });
    });

    document.querySelectorAll("#density-group .win-seg").forEach((btn) => {
      btn.addEventListener("click", () => {
        state.density = btn.dataset.density;
        document.querySelectorAll("#density-group .win-seg").forEach((b) => {
          b.classList.toggle("is-active", b === btn);
        });
        renderGrid();
      });
    });

    const searchInp = document.getElementById("search-input");
    const searchClear = document.getElementById("search-clear");
    searchInp.addEventListener("input", () => {
      state.search = searchInp.value;
      searchClear.hidden = state.search.length === 0;
      renderGrid();
    });
    searchClear.addEventListener("click", () => {
      state.search = "";
      searchInp.value = "";
      searchClear.hidden = true;
      renderGrid();
    });

    document.getElementById("sort-select").addEventListener("change", (e) => {
      state.sortBy = e.target.value;
      renderGrid();
    });

    document.getElementById("btn-refresh").addEventListener("click", () => post({ cmd: "refreshLibrary" }));
    document.getElementById("btn-refresh-displays").addEventListener("click", () => post({ cmd: "refreshLibrary" }));
    document.getElementById("btn-pause").addEventListener("click", () => post({ cmd: "togglePause" }));
    document.getElementById("btn-mute").addEventListener("click", () => post({ cmd: "toggleMute" }));
    document.getElementById("btn-reload").addEventListener("click", () => post({ cmd: "reloadWallpaper" }));

    document.getElementById("btn-insp-fav").addEventListener("click", () => {
      const wp = selectedWallpaper();
      if (wp) post({ cmd: "toggleFavorite", path: wp.path });
    });

    document.getElementById("btn-apply").addEventListener("click", () => applySelectedWallpaper(true));
    document.getElementById("btn-stop").addEventListener("click", () => post({ cmd: "stopWallpaper" }));
    document.getElementById("btn-open-folder").addEventListener("click", () => {
      const wp = selectedWallpaper();
      if (wp) post({ cmd: "openFolder", path: wp.path });
    });

    document.getElementById("btn-save-props").addEventListener("click", () => {
      const wp = selectedWallpaper();
      if (!wp) return;
      post({ cmd: "saveWallpaperProperties", path: wp.path, overrides: state.draftProps, apply_now: true });
    });

    const wpAudioEnabled = document.getElementById("wp-audio-enabled");
    const wpAudioVol = document.getElementById("wp-audio-vol");
    const wpAudioVolVal = document.getElementById("wp-audio-vol-val");
    const wpAudioVolRow = document.getElementById("wp-audio-vol-row");

    wpAudioEnabled.addEventListener("change", () => {
      const wp = selectedWallpaper();
      if (!wp) return;
      const muted = !wpAudioEnabled.checked;
      wpAudioVolRow.classList.toggle("is-muted-row", muted);
      post({
        cmd: "saveWallpaperAudio",
        path: wp.path,
        muted,
        volume: wp.audioVolume != null ? wp.audioVolume : null,
        apply_now: true,
      });
    });

    wpAudioVol.addEventListener("input", () => {
      wpAudioVolVal.textContent = `${wpAudioVol.value}%`;
      updateSliderFill(wpAudioVol);
    });

    wpAudioVol.addEventListener("change", () => {
      const wp = selectedWallpaper();
      if (!wp) return;
      const vol = Math.max(0, Math.min(100, Number(wpAudioVol.value) || 0));
      const muted = !wpAudioEnabled.checked || vol === 0;
      if (vol === 0) {
        wpAudioEnabled.checked = false;
        wpAudioVolRow.classList.add("is-muted-row");
      }
      post({
        cmd: "saveWallpaperAudio",
        path: wp.path,
        muted,
        volume: vol,
        apply_now: true,
      });
    });

    document.getElementById("btn-reset-props").addEventListener("click", () => {
      const wp = selectedWallpaper();
      if (!wp) return;
      state.draftProps = {};
      post({ cmd: "resetWallpaperProperties", path: wp.path, apply_now: true });
    });

    document.querySelectorAll("#fps-presets .win-seg").forEach((btn) => {
      btn.addEventListener("click", () => {
        const fps = Number(btn.dataset.fps);
        document.getElementById("set-fps").value = String(fps);
        syncFpsPresetButtons(fps);
      });
    });
    document.getElementById("set-fps").addEventListener("input", (e) => {
      syncFpsPresetButtons(Number(e.target.value));
    });
    const volInp = document.getElementById("set-volume");
    volInp.addEventListener("input", () => {
      document.getElementById("set-volume-val").textContent = `${volInp.value}%`;
      updateSliderFill(volInp);
    });

    document.getElementById("btn-browse-assets").addEventListener("click", () => post({ cmd: "browseFolder", target: "weAssets" }));
    document.getElementById("btn-browse-dir").addEventListener("click", () => post({ cmd: "browseFolder", target: "extraDir" }));
    document.getElementById("btn-open-config-dir").addEventListener("click", () => {
      if (state.configPath) post({ cmd: "openFolder", path: state.configPath });
    });

    document.getElementById("btn-save-settings").addEventListener("click", () => {
      const fps = Math.max(1, Math.min(240, Number(document.getElementById("set-fps").value) || 30));
      const vol = Math.max(0, Math.min(100, Number(volInp.value) || 0));
      const weAssets = document.getElementById("set-we-assets").value.trim();
      post({
        cmd: "saveSettings",
        target_fps: fps,
        master_volume: vol,
        muted: document.getElementById("set-muted").checked,
        pause_on_fullscreen: document.getElementById("set-pause-fs").checked,
        pause_on_maximized: document.getElementById("set-pause-max").checked,
        pause_on_battery_saver: document.getElementById("set-pause-bat").checked,
        high_perf_gpu: document.getElementById("set-gpu").value === "high",
        close_to_tray: document.getElementById("set-close-tray").checked,
        start_with_windows: document.getElementById("set-start-windows").checked,
        check_for_updates: document.getElementById("set-check-updates").checked,
        playlist_interval_minutes: Number(document.getElementById("set-playlist-interval").value) || 0,
        playlist_favorites_only: document.getElementById("set-playlist-fav").checked,
        playlist_shuffle: document.getElementById("set-playlist-shuffle").checked,
        we_assets_override: weAssets.length > 0 ? weAssets : null,
        extra_library_dirs: state.extraDirsDraft,
      });
    });

    window.addEventListener("keydown", (e) => {
      const tag = (e.target && e.target.tagName) ? e.target.tagName.toLowerCase() : "";
      const typing = tag === "input" || tag === "textarea" || tag === "select";
      if (e.key === "Escape") {
        closeContextMenu();
        closeImportMenu();
        if (document.activeElement === searchInp) {
          state.search = "";
          searchInp.value = "";
          searchClear.hidden = true;
          searchInp.blur();
          renderGrid();
        }
      } else if (e.key === "/" && !typing) {
        e.preventDefault();
        if (state.view === "discover") wsSearchInp.focus();
        else {
          if (state.view !== "installed" && state.view !== "favorites") switchView("installed");
          searchInp.focus();
        }
      } else if (e.key === " " && !typing && state.status.activePath) {
        e.preventDefault();
        post({ cmd: "togglePause" });
      }
    });

    window.addEventListener("blur", () => stopHoverAnimation());
    document.querySelectorAll(".grid-scroll").forEach((el) => {
      el.addEventListener("scroll", () => stopHoverAnimation(), { passive: true });
    });

    window.addEventListener("resize", () => {
      closeContextMenu();
      closeImportMenu();
      if (state.view === "displays") renderDisplays();
    });
  }

  document.addEventListener("DOMContentLoaded", () => {
    wireEvents();
    post({ cmd: "bootstrap" });
  });
})();
