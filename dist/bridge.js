(() => {
  if (!window.__TAURI__) return;

  document.documentElement.classList.add('tauri-native');
  const { invoke } = window.__TAURI__.core;
  const pill = document.getElementById('island');

  const syncRect = () => {
    if (!pill) return;
    const r = pill.getBoundingClientRect();
    invoke('update_pill_rect', {
      left: r.left,
      top: r.top,
      right: r.right,
      bottom: r.bottom,
      expanded: pill.classList.contains('expanded'),
      winW: window.innerWidth,
      winH: window.innerHeight,
    }).catch(() => {});
  };

  let syncEnd = 0;
  let rafId = null;
  const kickRectSync = (ms = 480) => {
    syncEnd = Math.max(syncEnd, performance.now() + ms);
    if (rafId) return;
    const tick = () => {
      syncRect();
      if (performance.now() < syncEnd) {
        rafId = requestAnimationFrame(tick);
      } else {
        rafId = null;
      }
    };
    rafId = requestAnimationFrame(tick);
  };

  const isPinned = () =>
    Boolean(document.getElementById('pinBtn')?.classList.contains('primary'));

  // Lock open when typing in inputs or dragging sliders
  const hasActiveInput = () => {
    const el = document.activeElement;
    return el && (el.tagName === 'INPUT' || el.tagName === 'TEXTAREA' || el.tagName === 'SELECT');
  };
  let pointerLocked = false;
  const updateLock = () => {
    const locked = Boolean(pointerLocked || hasActiveInput() || window.__notchPickerOpen);
    invoke('set_interaction_lock', { locked }).catch(() => {});
  };
  window.__refreshInteractionLock = updateLock;

  document.addEventListener('focusin', updateLock);
  document.addEventListener('focusout', () => setTimeout(updateLock, 120));
  window.__setPointerLock = (v) => {
    pointerLocked = Boolean(v);
    updateLock();
  };

  if (pill) {
    syncRect();
    new ResizeObserver(() => kickRectSync(320)).observe(pill);
    new MutationObserver(() => kickRectSync(360)).observe(pill, {
      attributes: true,
      attributeFilter: ['class', 'style'],
    });
    pill.addEventListener('transitionend', syncRect);
    window.addEventListener('resize', syncRect);
  }

  // Hover enter/exit emitted by Rust OS-level watcher (already debounced with grace delay!)
  window.__TAURI__.event
    ?.listen('notch:hover', ({ payload: inside }) => {
      if (!pill) return;
      window.dispatchEvent(new CustomEvent('native:hover', { detail: inside }));
      if (inside) {
        pill.classList.add('expanded');
        setTimeout(() => {
          const nb = document.getElementById('nextBtn');
          if (nb && pill.classList.contains('expanded') && !window.__loggedNextBtnHit) {
            window.__loggedNextBtnHit = true;
            const r = nb.getBoundingClientRect();
            const pr = pill.getBoundingClientRect();
            const topEl = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
            invoke('client_log', {
              level: 'info',
              context: 'nextBtn_probe',
              message: `win=${window.innerWidth}x${window.innerHeight} pill=(${pr.left.toFixed(1)},${pr.top.toFixed(1)},${pr.right.toFixed(1)},${pr.bottom.toFixed(1)}) next=(${r.left.toFixed(1)},${r.top.toFixed(1)},${r.right.toFixed(1)},${r.bottom.toFixed(1)}) hit=${topEl?.id || topEl?.tagName || 'none'}`,
            }).catch(() => {});
          }
        }, 380);
      } else if (!isPinned() && !hasActiveInput() && !pointerLocked && !window.__notchPickerOpen) {
        pill.classList.remove('expanded');
      }
      kickRectSync(520);
    })
    .catch(() => {});

  // Drag from Windows Explorer -> expand immediately & share files over LAN
  window.__TAURI__.event
    ?.listen('tauri://drag-enter', () => {
      pill?.classList.add('expanded');
      kickRectSync(480);
    })
    .catch(() => {});

  window.__TAURI__.event
    ?.listen('tauri://drag-drop', async ({ payload }) => {
      const paths = payload?.paths || [];
      if (!paths.length) return;
      pill?.classList.add('expanded');
      kickRectSync(480);
      window.dispatchEvent(new CustomEvent('native:file-drop', { detail: { paths } }));
    })
    .catch(() => {});

  // Phone connection & live file events
  window.__TAURI__.event
    ?.listen('phone:status', ({ payload }) => {
      window.dispatchEvent(new CustomEvent('native:phone-status', { detail: payload }));
    })
    .catch(() => {});

  window.__TAURI__.event
    ?.listen('phone:files-changed', ({ payload }) => {
      window.dispatchEvent(new CustomEvent('native:files-changed', { detail: payload }));
    })
    .catch(() => {});

  window.__TAURI__.event
    ?.listen('phone:file-received', ({ payload }) => {
      pill?.classList.add('expanded');
      kickRectSync(480);
      window.dispatchEvent(new CustomEvent('native:file-received', { detail: payload }));
    })
    .catch(() => {});

  // Live Control Center -> Notch theme & module config sync
  window.__TAURI__.event
    ?.listen('notch:config-updated', ({ payload }) => {
      try {
        const cfg = typeof payload === 'string' ? JSON.parse(payload) : payload;
        window.dispatchEvent(new CustomEvent('native:config', { detail: cfg }));
      } catch (_) {}
    })
    .catch(() => {});

  // Direct fast media push right after Play/Pause/Next/Prev
  window.__TAURI__.event
    ?.listen('native:media', ({ payload }) => {
      window.dispatchEvent(new CustomEvent('native:media', { detail: payload }));
    })
    .catch(() => {});

  // Horizontal notch drag position sync (persists across launches)
  window.__TAURI__.event
    ?.listen('notch:position-changed', ({ payload: ratio }) => {
      if (typeof ratio === 'number' && Number.isFinite(ratio)) {
        const clamped = Math.max(0, Math.min(1, ratio));
        localStorage.setItem('notch_pos_x_ratio', String(clamped));
        window.dispatchEvent(new CustomEvent('native:position', { detail: clamped }));
      }
    })
    .catch(() => {});

  // Restore saved horizontal position on launch
  const savedPosX = Number(localStorage.getItem('notch_pos_x_ratio'));
  if (Number.isFinite(savedPosX) && localStorage.getItem('notch_pos_x_ratio') !== null) {
    invoke('set_notch_x_ratio', { ratio: Math.max(0, Math.min(1, savedPosX)) }).catch(() => {});
  }

  window.NativeIsland = {
    getMedia: () => invoke('get_media_info'),
    refreshMedia: () => invoke('refresh_media'),
    mediaAction: (action) => invoke('media_control', { action }),
    seekMedia: (positionSec) => invoke('seek_media', { positionSec }),
    openMediaApp: () => invoke('open_media_app'),
    getStartupEnabled: () => invoke('get_startup_enabled'),
    setStartupEnabled: (enabled) => invoke('set_startup_enabled', { enabled }),
    getStats: () => invoke('get_system_stats'),
    getAudio: () => invoke('get_audio_state'),
    setVolume: (level) => invoke('set_master_volume', { level }),
    toggleMic: () => invoke('toggle_mic_mute'),
    getBluetooth: () => invoke('list_bluetooth_devices'),
    setBluetooth: (enable) => invoke('toggle_bluetooth_radio', { enable }),
    copyText: (text) => invoke('set_clipboard_text', { text }),
    readClipboard: () => invoke('get_clipboard_text'),
    setHoverDelay: (ms) => invoke('set_hover_delay', { ms }),
    startNotchDrag: () => invoke('start_notch_drag'),
    setNotchXRatio: (ratio) => invoke('set_notch_x_ratio', { ratio }),
    openUrl: (url) => invoke('open_external_url', { url }),
    hideToTray: () => invoke('hide_to_tray'),
    openSettings: () => invoke('open_settings_window'),
    clientLog: (level, context, message) =>
      invoke('client_log', { level, context, message }).catch(() => {}),
    broadcastConfig: (config) => invoke('broadcast_config', { config: typeof config === 'string' ? config : JSON.stringify(config) }),
    getLanInfo: () => invoke('get_lan_info'),
    setPairIp: (ip) => invoke('set_pair_ip', { ip }),
    regeneratePairToken: () => invoke('regenerate_pair_token'),
    getSharedFiles: () => invoke('get_shared_files'),
    shareFile: (path) => invoke('share_file_over_lan', { path }),
    removeSharedFile: (id) => invoke('remove_shared_file', { id }),
    openSharedFile: (id) => invoke('open_shared_file', { id }),
    revealSharedFile: (id) => invoke('reveal_shared_file', { id }),
    openDownloadsFolder: () => invoke('open_downloads_folder'),
    kickRectSync,
  };

  let sysPolling = false;
  setInterval(async () => {
    if (sysPolling) return;
    sysPolling = true;
    try {
      const [stats, audio] = await Promise.all([
        window.NativeIsland.getStats().catch(() => null),
        window.NativeIsland.getAudio().catch(() => null),
      ]);
      if (stats) {
        window.dispatchEvent(
          new CustomEvent('native:system', {
            detail: {
              stats,
              audio: audio || { volume: 0, mic_muted: false },
            },
          })
        );
      }
    } finally {
      sysPolling = false;
    }
  }, 1000);

  let mediaPolling = false;
  let mediaErrCount = 0;
  let lastAutoRefreshAt = 0;
  let hasMediaOnce = false;
  const isNoSessionMsg = (err) => /no active media session/i.test(String(err || ''));

  setInterval(async () => {
    if (mediaPolling) return;
    mediaPolling = true;
    try {
      try {
        const media = await window.NativeIsland.getMedia();
        mediaErrCount = 0;
        hasMediaOnce = true;
        window.dispatchEvent(new CustomEvent('native:media-error', { detail: null }));
        window.dispatchEvent(new CustomEvent('native:media', { detail: media }));
      } catch (err) {
        const msg = String(err || '');
        if (isNoSessionMsg(msg)) {
          mediaErrCount = 0;
          hasMediaOnce = true;
          window.dispatchEvent(new CustomEvent('native:media-error', { detail: null }));
          window.dispatchEvent(new CustomEvent('native:media', { detail: null }));
        } else {
          mediaErrCount += 1;
          window.dispatchEvent(new CustomEvent('native:media-error', { detail: msg }));
          if (!hasMediaOnce || mediaErrCount >= 2) {
            window.dispatchEvent(new CustomEvent('native:media', { detail: null }));
          }
          // Self-healing auto-refresh when SMTC hits repeated errors (e.g. 0x80010002)
          if (mediaErrCount >= 3 && Date.now() - lastAutoRefreshAt >= 10000) {
            lastAutoRefreshAt = Date.now();
            window.NativeIsland.clientLog?.('info', 'media_auto_refresh', `triggering auto-refresh after ${mediaErrCount} errors: ${msg}`);
            try {
              const res = await window.NativeIsland.refreshMedia();
              if (res?.status === 'ok' || res?.status === 'empty' || res?.status === 'fallback') {
                mediaErrCount = 0;
              }
              if (res?.status === 'error') {
                window.dispatchEvent(new CustomEvent('native:media-error', { detail: res.message || msg }));
              } else {
                window.dispatchEvent(new CustomEvent('native:media-error', { detail: null }));
              }
              window.dispatchEvent(new CustomEvent('native:media', { detail: res?.media || null }));
            } catch (_) {}
          }
        }
      }
    } finally {
      mediaPolling = false;
    }
  }, 1000);
})();
