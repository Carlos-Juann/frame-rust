(() => {
  "use strict";

  const state = {
    view: "installed", // "installed" | "favorites" | "displays" | "settings"
    library: [],
    scannedRoots: [],
    monitors: [],
    settings: null,
    status: {
      state: "stopped",
      activePath: null,
      activeTitle: null,
      pid: null,
      memoryMb: null,
      paused: false,
      muted: false,
      lastError: null,
    },
    configPath: "",
    selectedKey: null,
    ctxTargetKey: null,
    filterType: "all",
    filterAudio: false,
    sortBy: "title",
    density: "medium",
    search: "",
    draftProps: {},
    extraDirsDraft: [],
    toastTimer: null,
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
    state.toastTimer = setTimeout(() => {
      el.hidden = true;
    }, 3400);
  }

  window.__frameReceiveState = function (snapshot) {
    if (snapshot.accent) applyWindowsAccent(snapshot.accent);
    state.library = snapshot.library || [];
    state.scannedRoots = snapshot.scannedRoots || [];
    state.monitors = snapshot.monitors || [];
    state.settings = snapshot.settings || state.settings;
    state.status = snapshot.status || state.status;
    state.configPath = snapshot.configPath || state.configPath;

    if (state.settings) {
      state.extraDirsDraft = [...(state.settings.extraLibraryDirs || [])];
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

  // Lightweight live telemetry push (RAM + worker state without re-rendering grid/inspector).
  window.__frameReceiveStatus = function (status) {
    state.status = status || state.status;
    renderLiveRailCard();
    renderStatusbar();
  };

  function selectedWallpaper() {
    return state.library.find((w) => w.key === state.selectedKey) || null;
  }

  function resetDraftFromSelected() {
    const wp = selectedWallpaper();
    state.draftProps = wp ? { ...(wp.overrides || {}) } : {};
  }

  function renderAll() {
    renderNavCounts();
    renderLiveRailCard();
    renderGrid();
    renderInspector();
    renderDisplays();
    renderSettings();
    renderStatusbar();
  }

  function renderNavCounts() {
    document.getElementById("nav-count").textContent = String(state.library.length);
    const favCount = state.library.filter((w) => w.isFavorite).length;
    document.getElementById("nav-fav-count").textContent = String(favCount);
    document.getElementById("nav-display-count").textContent = String(state.monitors.length);
  }

  function renderLiveRailCard() {
    const dot = document.getElementById("status-dot");
    const title = document.getElementById("live-title");
    const meta = document.getElementById("live-meta");
    const btnPause = document.getElementById("btn-pause");
    const btnMute = document.getElementById("btn-mute");
    const btnReload = document.getElementById("btn-reload");
    const iconPause = document.getElementById("icon-pause");

    dot.className = `status-dot is-${state.status.state || "stopped"}`;
    const hasActive = Boolean(state.status.activePath);

    const ramText = state.status.memoryMb != null
      ? `${state.status.memoryMb.toFixed(1)} MB`
      : "0 MB";

    if (state.status.state === "running") {
      title.textContent = state.status.activeTitle || "Active Wallpaper";
      const fps = state.settings ? `${state.settings.targetFps} FPS` : "";
      meta.textContent = `${fps} · ${ramText}`;
    } else if (state.status.state === "paused") {
      title.textContent = state.status.activeTitle || "Wallpaper";
      meta.textContent = "Paused · 0% GPU";
    } else if (state.status.state === "error") {
      title.textContent = "Worker error";
      meta.textContent = state.status.lastError || "Check wallpaper";
    } else {
      title.textContent = "No active wallpaper";
      meta.textContent = "Idle · 0 MB";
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
    const favoritesOnly = state.view === "favorites";
    const list = state.library.filter((w) => {
      if (favoritesOnly && !w.isFavorite) return false;
      if (state.filterType !== "all" && w.wallpaperType.toLowerCase() !== state.filterType) {
        return false;
      }
      if (state.filterAudio && !w.audioReactive) {
        return false;
      }
      if (q) {
        const hay = `${w.title} ${w.id} ${w.wallpaperType} ${w.source}`.toLowerCase();
        if (!hay.includes(q)) return false;
      }
      return true;
    });

    list.sort((a, b) => {
      if (state.sortBy === "type") {
        return a.wallpaperType.localeCompare(b.wallpaperType) || a.title.localeCompare(b.title);
      }
      if (state.sortBy === "source") {
        return a.source.localeCompare(b.source) || a.title.localeCompare(b.title);
      }
      return a.title.localeCompare(b.title);
    });
    return list;
  }

  function renderGrid() {
    const grid = document.getElementById("wallpaper-grid");
    const empty = document.getElementById("empty-state");
    const emptyTitle = document.getElementById("empty-title");
    const emptySub = document.getElementById("empty-sub");
    const items = getFilteredLibrary();
    const activeNorm = normPath(state.status.activePath);

    grid.className = `wallpaper-grid is-${state.density}`;
    grid.innerHTML = "";
    empty.hidden = items.length > 0;
    if (items.length === 0) {
      if (state.view === "favorites") {
        emptyTitle.textContent = "No favorite wallpapers yet";
        emptySub.textContent = "Click the star icon on any wallpaper tile or right-click to pin favorites.";
      } else {
        emptyTitle.textContent = "No wallpapers match this filter";
        emptySub.textContent = "Adjust your search filter or add a custom folder in Settings.";
      }
    }

    const frag = document.createDocumentFragment();
    for (const wp of items) {
      const card = document.createElement("div");
      card.className = "wp-card";
      if (wp.key === state.selectedKey) card.classList.add("is-selected");
      card.tabIndex = 0;
      card.dataset.key = wp.key;

      if (wp.previewUrl) {
        const img = document.createElement("img");
        img.className = "wp-card-img";
        img.loading = "lazy";
        img.decoding = "async";
        img.src = wp.previewUrl;
        img.alt = wp.title;
        card.appendChild(img);
      } else {
        const ph = document.createElement("div");
        ph.className = "wp-card-placeholder";
        ph.textContent = wp.wallpaperType.toUpperCase();
        card.appendChild(ph);
      }

      const top = document.createElement("div");
      top.className = "wp-card-top";

      const badges = document.createElement("div");
      badges.className = "wp-card-badges";
      const typePill = document.createElement("span");
      typePill.className = "type-pill";
      typePill.textContent = wp.wallpaperType;
      badges.appendChild(typePill);

      if (activeNorm && wp.normKey === activeNorm && state.status.state !== "stopped") {
        const live = document.createElement("span");
        live.className = "active-pill";
        live.textContent = state.status.paused ? "PAUSED" : "ACTIVE";
        badges.appendChild(live);
      }
      top.appendChild(badges);

      const favBtn = document.createElement("button");
      favBtn.className = "card-fav-btn" + (wp.isFavorite ? " is-fav" : "");
      favBtn.title = wp.isFavorite ? "Remove from Favorites" : "Add to Favorites";
      favBtn.innerHTML = '<svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4"><path d="M8 2.2L9.75 5.75L13.7 6.32L10.85 9.1L11.52 13.02L8 11.17L4.48 13.02L5.15 9.1L2.3 6.32L6.25 5.75L8 2.2Z" stroke-linejoin="round"/></svg>';
      favBtn.addEventListener("click", (e) => {
        e.stopPropagation();
        post({ cmd: "toggleFavorite", path: wp.path });
      });
      top.appendChild(favBtn);

      card.appendChild(top);

      const footer = document.createElement("div");
      footer.className = "wp-card-footer";
      const t = document.createElement("div");
      t.className = "wp-card-title";
      t.textContent = wp.title;
      footer.appendChild(t);
      card.appendChild(footer);

      card.addEventListener("click", () => {
        if (state.selectedKey !== wp.key) {
          state.selectedKey = wp.key;
          resetDraftFromSelected();
          renderGrid();
          renderInspector();
        }
      });

      card.addEventListener("dblclick", () => {
        state.selectedKey = wp.key;
        applySelectedWallpaper(true);
      });

      card.addEventListener("contextmenu", (e) => {
        e.preventDefault();
        e.stopPropagation();
        state.selectedKey = wp.key;
        state.ctxTargetKey = wp.key;
        resetDraftFromSelected();
        renderGrid();
        renderInspector();
        openContextMenu(e.clientX, e.clientY, wp);
      });

      card.addEventListener("keydown", (e) => {
        if (e.key === "Enter") {
          state.selectedKey = wp.key;
          applySelectedWallpaper(true);
        }
      });

      frag.appendChild(card);
    }
    grid.appendChild(frag);
  }

  function openContextMenu(x, y, wp) {
    const menu = document.getElementById("ctx-menu");
    document.getElementById("ctx-fav-label").textContent = wp.isFavorite
      ? "Remove from Favorites"
      : "Add to Favorites";
    menu.hidden = false;
    const mw = menu.offsetWidth || 200;
    const mh = menu.offsetHeight || 168;
    const left = Math.min(x, window.innerWidth - mw - 8);
    const top = Math.min(y, window.innerHeight - mh - 8);
    menu.style.left = `${Math.max(6, left)}px`;
    menu.style.top = `${Math.max(6, top)}px`;
  }

  function closeContextMenu() {
    document.getElementById("ctx-menu").hidden = true;
    state.ctxTargetKey = null;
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

    document.getElementById("insp-type").textContent = wp.wallpaperType;
    document.getElementById("btn-insp-fav").classList.toggle("is-fav", Boolean(wp.isFavorite));
    document.getElementById("insp-title").textContent = wp.title;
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

    renderPropertiesEditor(wp);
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
        inp.addEventListener("change", () => {
          state.draftProps[prop.key] = inp.checked;
        });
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
          if (String(opt.value) === String(currentVal)) {
            el.selected = true;
          }
          sel.appendChild(el);
        }
        sel.addEventListener("change", () => {
          try {
            state.draftProps[prop.key] = JSON.parse(sel.value);
          } catch {
            state.draftProps[prop.key] = sel.value;
          }
        });
        row.appendChild(sel);
      } else {
        row.classList.add("is-stacked");
        const inp = document.createElement("input");
        inp.type = "text";
        inp.className = "win-input";
        inp.value = currentVal != null ? String(currentVal) : "";
        inp.addEventListener("input", () => {
          state.draftProps[prop.key] = inp.value;
        });
        row.appendChild(inp);
      }

      list.appendChild(row);
    }
  }

  function formatNum(v) {
    return Number.isInteger(v) ? String(v) : v.toFixed(2);
  }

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
    const volInp = document.getElementById("set-volume");
    volInp.value = String(state.settings.masterVolume);
    updateSliderFill(volInp);
    document.getElementById("set-volume-val").textContent = `${state.settings.masterVolume}%`;
    document.getElementById("set-muted").checked = Boolean(state.settings.muted);
    document.getElementById("set-close-tray").checked = Boolean(state.settings.closeToTray);
    document.getElementById("set-we-assets").value = state.settings.weAssetsOverride || "";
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
    const pid = state.status.pid ? ` (PID ${state.status.pid})` : "";
    el.textContent = `${state.library.length} wallpapers · ${state.monitors.length} display(s)${ram}${pid}`;
  }

  function switchView(viewName) {
    state.view = viewName;
    document.querySelectorAll(".rail-item[data-view]").forEach((t) => {
      const active = t.dataset.view === viewName;
      t.classList.toggle("is-active", active);
      t.setAttribute("aria-selected", active ? "true" : "false");
    });

    const isLib = viewName === "installed" || viewName === "favorites";
    document.getElementById("view-library").classList.toggle("is-active", isLib);
    document.getElementById("view-displays").classList.toggle("is-active", viewName === "displays");
    document.getElementById("view-settings").classList.toggle("is-active", viewName === "settings");

    if (isLib) {
      document.getElementById("library-heading").textContent =
        viewName === "favorites" ? "Favorites" : "Installed";
      renderGrid();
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
    // Prevent generic web browser context menu on app chrome.
    window.addEventListener("contextmenu", (e) => {
      const tag = (e.target && e.target.tagName) ? e.target.tagName.toLowerCase() : "";
      if (tag !== "input" && tag !== "textarea") {
        e.preventDefault();
      }
      if (!e.target.closest(".wp-card")) {
        closeContextMenu();
      }
    });

    window.addEventListener("click", (e) => {
      if (!e.target.closest("#ctx-menu")) {
        closeContextMenu();
      }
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
      }
    });

    document.getElementById("btn-rail-toggle").addEventListener("click", () => {
      document.getElementById("nav-rail").classList.toggle("is-collapsed");
    });

    document.querySelectorAll(".rail-item[data-view]").forEach((tab) => {
      tab.addEventListener("click", () => switchView(tab.dataset.view));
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

    document.querySelectorAll("#type-filters .win-seg").forEach((btn) => {
      btn.addEventListener("click", () => {
        state.filterType = btn.dataset.type;
        document.querySelectorAll("#type-filters .win-seg").forEach((b) => {
          b.classList.toggle("is-active", b === btn);
        });
        renderGrid();
      });
    });

    const audioBtn = document.getElementById("filter-audio");
    audioBtn.addEventListener("click", () => {
      state.filterAudio = !state.filterAudio;
      audioBtn.classList.toggle("is-active", state.filterAudio);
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
      post({
        cmd: "saveWallpaperProperties",
        path: wp.path,
        overrides: state.draftProps,
        apply_now: true,
      });
    });

    document.getElementById("btn-reset-props").addEventListener("click", () => {
      const wp = selectedWallpaper();
      if (!wp) return;
      state.draftProps = {};
      post({ cmd: "resetWallpaperProperties", path: wp.path, apply_now: true });
    });

    // Settings controls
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

    document.getElementById("btn-browse-assets").addEventListener("click", () => {
      post({ cmd: "browseFolder", target: "weAssets" });
    });
    document.getElementById("btn-browse-dir").addEventListener("click", () => {
      post({ cmd: "browseFolder", target: "extraDir" });
    });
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
        we_assets_override: weAssets.length > 0 ? weAssets : null,
        extra_library_dirs: state.extraDirsDraft,
      });
    });

    // Global keyboard shortcuts
    window.addEventListener("keydown", (e) => {
      const tag = (e.target && e.target.tagName) ? e.target.tagName.toLowerCase() : "";
      const typing = tag === "input" || tag === "textarea" || tag === "select";

      if (e.key === "Escape") {
        closeContextMenu();
        if (document.activeElement === searchInp) {
          state.search = "";
          searchInp.value = "";
          searchClear.hidden = true;
          searchInp.blur();
          renderGrid();
        }
      } else if (e.key === "/" && !typing) {
        e.preventDefault();
        if (state.view !== "installed" && state.view !== "favorites") {
          switchView("installed");
        }
        searchInp.focus();
      } else if (e.key === " " && !typing && state.status.activePath) {
        e.preventDefault();
        post({ cmd: "togglePause" });
      }
    });

    window.addEventListener("resize", () => {
      closeContextMenu();
      if (state.view === "displays") renderDisplays();
    });
  }

  document.addEventListener("DOMContentLoaded", () => {
    wireEvents();
    post({ cmd: "bootstrap" });
  });
})();
