(function () {
  const CMD_FILE = './macdock_play_cmd.json';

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

  async function init() {
    const store = await waitForStore(20000);
    if (!store) return;
    let lastTs = 0;
    let busy = false;
    setInterval(async () => {
      if (busy) return;
      busy = true;
      try {
        if (await betterncm.fs.exists(CMD_FILE)) {
          const raw = await betterncm.fs.readFileText(CMD_FILE);
          await betterncm.fs.remove(CMD_FILE).catch(() => {});
          const cmd = JSON.parse(raw || '{}');
          const ts = Number(cmd.ts || 0);
          if (ts && ts === lastTs) return;
          lastTs = ts;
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
              }
            });
          } else if (idStr) {
            store.dispatch({
              type: 'playingList/jump2Track',
              payload: {
                flag: 0,
                type: 'call',
                assignedResourceId: idStr,
                triggerScene: 'playingList',
              }
            });
          }
        }
      } catch (_) {
      } finally {
        busy = false;
      }
    }, 120);
  }

  if (typeof plugin !== 'undefined' && typeof plugin.onLoad === 'function') {
    plugin.onLoad(() => { init(); });
  } else {
    setTimeout(init, 1500);
  }
})();
