(function () {
  const CMD_FILE = './macdock_play_cmd.json';
  const PORT_FILE = './macdock_bridge_port.txt';

  function findStoreFromFiber() {
    try {
      const root = document.querySelector('#root');
      const s = root?._reactRootContainer?._internalRoot?.current?.child?.child?.memoizedProps?.store;
      if (s && typeof s.dispatch === 'function') return s;
      const el = root?.firstElementChild;
      if (!el) return null;
      const key = Object.keys(el).find(k => k.startsWith('__reactFiber$') || k.startsWith('__reactInternalInstance$'));
      let f = key ? el[key] : null;
      while (f) {
        if (f.memoizedProps?.store && typeof f.memoizedProps.store.dispatch === 'function') {
          return f.memoizedProps.store;
        }
        f = f.return;
      }
    } catch (_) {}
    return null;
  }

  async function waitForStore(timeoutMs) {
    const t0 = Date.now();
    while (Date.now() - t0 < timeoutMs) {
      const s = findStoreFromFiber();
      if (s) return s;
      await new Promise(r => setTimeout(r, 200));
    }
    return null;
  }

  function pickTrack(list, idStr, idx) {
    if (!Array.isArray(list) || !list.length) return null;
    if (idStr) {
      const hit = list.find(x =>
        String(x?.resourceId ?? '') === idStr ||
        String(x?.id ?? '') === idStr ||
        String(x?.track?.id ?? '') === idStr
      );
      if (hit) return hit;
    }
    if (typeof idx === 'number' && idx >= 0 && idx < list.length) {
      const sorted = [...list].sort((a, b) => (a?.displayOrder ?? 0) - (b?.displayOrder ?? 0));
      return sorted[idx] || list[idx];
    }
    return null;
  }

  let lastTs = 0;
  function handleCommand(store, cmd) {
    if (!cmd || typeof cmd !== 'object') return;
    const ts = Number(cmd.ts || 0);
    if (ts && ts === lastTs) return;
    if (ts) lastTs = ts;

    const action = cmd.cmd || 'play';
    if (action === 'next') {
      store.dispatch({ type: 'playingList/jump2Track', payload: { flag: 1, type: 'call', triggerScene: 'hotKey' } });
      return;
    }
    if (action === 'prev') {
      store.dispatch({ type: 'playingList/jump2Track', payload: { flag: -1, type: 'call', triggerScene: 'hotKey' } });
      return;
    }
    if (action === 'toggle') {
      const playing = store.getState()?.playing?.playingState === 2;
      store.dispatch({
        type: playing ? 'playing/pause' : 'playing/resume',
        payload: { triggerScene: 'desktopLyric' },
      });
      return;
    }

    const idStr = cmd.id ? String(cmd.id) : '';
    const idx = typeof cmd.index === 'number' ? cmd.index : -1;
    const list = store.getState()?.playingList?.curPlayingList || [];
    const item = pickTrack(list, idStr, idx);
    if (item) {
      store.dispatch({
        type: 'playing/setPlaying',
        payload: {
          trackIn: item,
          playingState: 2,
          isForceSetPlaying: true,
          triggerScene: 'playingList',
        },
      });
    } else if (idStr) {
      store.dispatch({
        type: 'playingList/jump2Track',
        payload: {
          flag: 0,
          type: 'call',
          assignedResourceId: idStr,
          triggerScene: 'playingList',
        },
      });
    }
  }

  async function readPort() {
    try {
      if (!(await betterncm.fs.exists(PORT_FILE))) return 0;
      const raw = (await betterncm.fs.readFileText(PORT_FILE)) || '';
      const port = parseInt(raw.trim(), 10);
      return port > 1024 && port < 65536 ? port : 0;
    } catch (_) {
      return 0;
    }
  }

  // Instant HTTP long-poll loop: never throttled by CEF background timers even when minimized to tray.
  async function longPollLoop(store) {
    let port = 0;
    for (;;) {
      try {
        if (!port) {
          port = await readPort();
          if (!port) {
            await new Promise(r => setTimeout(r, 800));
            continue;
          }
        }
        const res = await fetch('http://127.0.0.1:' + port + '/poll', { cache: 'no-store' });
        if (res.status === 200) {
          const cmd = await res.json();
          handleCommand(store, cmd);
        } else if (res.status !== 204) {
          port = 0;
          await new Promise(r => setTimeout(r, 500));
        }
      } catch (_) {
        port = 0;
        await new Promise(r => setTimeout(r, 500));
      }
    }
  }

  async function init() {
    const store = await waitForStore(20000);
    if (!store) return;

    // 1. Primary zero-latency push channel
    longPollLoop(store);

    // 2. Fallback file check if MacDock restarted before long-poll reconnected
    let busy = false;
    setInterval(async () => {
      if (busy) return;
      busy = true;
      try {
        if (await betterncm.fs.exists(CMD_FILE)) {
          const raw = await betterncm.fs.readFileText(CMD_FILE);
          await betterncm.fs.remove(CMD_FILE).catch(() => {});
          handleCommand(store, JSON.parse(raw || '{}'));
        }
      } catch (_) {
      } finally {
        busy = false;
      }
    }, 300);
  }

  if (typeof plugin !== 'undefined' && typeof plugin.onLoad === 'function') {
    plugin.onLoad(() => { init(); });
  } else {
    setTimeout(init, 1500);
  }
})();
