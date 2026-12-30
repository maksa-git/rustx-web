/* CSP-safe zero-dep GPU micro-spring helper (transform & opacity only, frame-drop adaptive). */
(() => {
  'use strict';
  const root = document.documentElement;
  const mq = window.matchMedia && matchMedia('(prefers-reduced-motion: reduce)');
  const ex = new WeakMap();
  let explicitMode = 'normal'; // 'normal' | 'low-fps' | 'reduced'

  const prefersReduced = () => !!(mq && mq.matches);
  const getMotionMode = () => {
    if (prefersReduced() || explicitMode === 'reduced') return 'reduced';
    return explicitMode;
  };
  const rm = () => getMotionMode() === 'reduced';
  const isConstrained = () => getMotionMode() !== 'normal';

  function syncMotionAttr() {
    const mode = getMotionMode();
    if (mode === 'normal') root.removeAttribute('data-motion');
    else root.setAttribute('data-motion', mode);
  }

  function setMotionMode(mode) {
    const next = mode === 'reduced' || mode === 'low-fps' ? mode : 'normal';
    if (next === explicitMode && root.getAttribute('data-motion') === (getMotionMode() === 'normal' ? null : getMotionMode())) {
      return getMotionMode();
    }
    explicitMode = next;
    syncMotionAttr();
    return getMotionMode();
  }

  // Scale micro-animation durations cleanly across normal, low-fps, and reduced modes.
  function duration(baseMs = 90) {
    const mode = getMotionMode();
    if (mode === 'reduced') return 0;
    if (mode === 'low-fps') return Math.min(50, Math.max(30, Math.round(baseMs * 0.5)));
    return Math.max(0, Math.round(baseMs));
  }

  // Unconditionally stable critically-damped analytical spring step (safe under any frame drop).
  // `state` = { value, velocity }. Settles in ~5-6 frames at 60Hz (~85-100ms), 2-3 frames at 30Hz.
  function stepSpring(state, target, dtSecs, opts = {}) {
    if (!state || rm()) {
      if (state) { state.value = target; state.velocity = 0; }
      return false;
    }
    const omega = opts.omega || (opts.stiffness ? Math.sqrt(opts.stiffness) : 58);
    const eps = opts.epsilon || 0.004;
    const maxDt = opts.maxDt || 0.085;
    const snapGap = opts.snapGap || 0.075;

    if (!Number.isFinite(dtSecs) || dtSecs <= 0) {
      return Math.abs(target - state.value) > eps || Math.abs(state.velocity) > eps;
    }
    if ((explicitMode === 'low-fps' && dtSecs >= 0.04) || dtSecs >= snapGap * 1.6) {
      state.value = target;
      state.velocity = 0;
      return false;
    }

    const dt = Math.min(dtSecs, maxDt);
    const disp = state.value - target;
    const c = state.velocity + omega * disp;
    const exp = Math.exp(-omega * dt);
    state.value = target + (disp + c * dt) * exp;
    state.velocity = (state.velocity - omega * c * dt) * exp;

    if (Math.abs(target - state.value) <= eps && Math.abs(state.velocity) <= eps * omega) {
      state.value = target;
      state.velocity = 0;
      return false;
    }
    return true;
  }

  if (mq && mq.addEventListener) {
    mq.addEventListener('change', syncMotionAttr);
  }
  syncMotionAttr();

  function updateIndicator(box, act) {
    if (!box) return;
    let ind = box.querySelector('.view-switch-indicator,.adw-pill-indicator');
    if (!ind) {
      ind = document.createElement('span');
      ind.className = 'adw-pill-indicator';
      ind.setAttribute('aria-hidden', 'true');
      box.prepend(ind);
    }
    box.classList.add('has-indicator');
    if (!act || act.hidden || !act.offsetWidth) { ind.style.opacity = '0'; return; }
    ind.style.width = act.offsetWidth + 'px';
    ind.style.height = act.offsetHeight + 'px';
    const tf = `translate3d(${act.offsetLeft}px,${act.offsetTop}px,0)`;
    if (!ind.dataset.placed || isConstrained()) {
      ind.style.transition = 'none';
      ind.style.transform = tf;
      ind.style.opacity = '1';
      if (!ind.dataset.placed) {
        void ind.offsetWidth;
        ind.dataset.placed = '1';
      }
      ind.style.transition = '';
    } else {
      ind.style.transform = tf;
      ind.style.opacity = '1';
    }
  }

  // Batched micro-stagger (caps total delay & animated count; zero per-child reflow).
  function staggerChildren(box, step = 12, max = 60, maxCount = 10) {
    if (!box) return;
    const len = box.children.length;
    if (!len) return;
    const skip = isConstrained() || len > 32;
    const limit = Math.min(len, maxCount);
    for (let i = 0; i < len; i++) {
      const el = box.children[i];
      el.classList.remove('spring-enter');
      el.style.removeProperty('--stagger');
      el.style.removeProperty('--stagger-delay');
    }
    if (skip) return;
    // Single layout flush outside the loop to retrigger CSS animation cleanly.
    void box.offsetWidth;
    for (let i = 0; i < limit; i++) {
      const el = box.children[i];
      el.style.setProperty('--stagger', i);
      el.style.setProperty('--stagger-delay', Math.min(i * step, max) + 'ms');
      el.classList.add('spring-enter');
    }
  }

  function cancelExit(el) {
    if (!el) return;
    const rec = ex.get(el);
    if (rec) rec.cancel();
    else delete el.dataset.closing;
    el.classList.remove('is-exiting');
  }

  function animateExit(el, done, o = {}) {
    const run = () => { if (typeof done === 'function') done(); };
    const cls = o.className || '';
    const mode = getMotionMode();
    if (!el || mode === 'reduced') {
      if (el) { cancelExit(el); if (cls) el.classList.remove(cls); delete el.dataset.closing; }
      return run();
    }
    cancelExit(el);
    const ms = duration(o.duration || o.timeoutMs || 85);
    if (ms <= 0) {
      return run();
    }
    el.dataset.closing = 'true';
    let hit = false, tid = 0, a = null;
    const cleanup = () => {
      if (tid) { clearTimeout(tid); tid = 0; }
      if (a) { const anim = a; a = null; anim.onfinish = anim.oncancel = null; anim.cancel(); }
      if (cls) { el.classList.remove(cls); el.removeEventListener('animationend', onEnd); }
      if (ex.get(el) === rec) ex.delete(el);
    };
    const onEnd = (e) => { if (e.target === el) end(); };
    const rec = {
      cancel() {
        if (hit) return;
        hit = true;
        cleanup();
        delete el.dataset.closing;
      },
    };
    const end = () => {
      if (hit) return;
      hit = true;
      const ok = el.dataset.closing === 'true';
      cleanup();
      if (ok) { delete el.dataset.closing; run(); }
    };
    ex.set(el, rec);
    if (cls) {
      el.classList.add(cls);
      el.addEventListener('animationend', onEnd);
    } else if (el.animate) {
      const ft = getComputedStyle(el).transform;
      const targetTf = mode === 'low-fps'
        ? (ft === 'none' ? 'translate3d(0,0,0)' : ft)
        : (o.transform || 'translate3d(0,5px,0) scale(0.97)');
      a = el.animate(
        [{ opacity: 1, transform: ft === 'none' ? 'translate3d(0,0,0) scale(1)' : ft },
         { opacity: 0, transform: targetTf }],
        { duration: ms, easing: mode === 'low-fps' ? 'linear' : 'cubic-bezier(0.4,0,1,1)', fill: 'forwards' }
      );
      a.onfinish = end;
    }
    tid = setTimeout(end, ms + 35);
  }

  function bindScrollHeader(src, hdr, min = 4) {
    if (!src || !hdr) return () => {};
    let raf = 0;
    const upd = () => { raf = 0; hdr.classList.toggle('scrolled', (src === window ? scrollY : src.scrollTop) > min); };
    const fn = () => { if (!raf) raf = requestAnimationFrame(upd); };
    upd();
    src.addEventListener('scroll', fn, { passive: true });
    return () => { src.removeEventListener('scroll', fn); if (raf) cancelAnimationFrame(raf); };
  }

  function bindPress(rootEl = document) {
    if (!rootEl || prefersReduced()) return () => {};
    let cur = null;
    const sel = 'button,a.button,.btn-pill,.adw-pressable';
    const clr = () => { if (cur) { cur.classList.remove('is-pressed'); cur = null; } };
    const dn = (e) => {
      if (rm()) return;
      const t = e.target.closest?.(sel);
      if (!t || t.disabled) return;
      clr();
      (cur = t).classList.add('is-pressed');
    };
    const lv = (e) => { if (cur && e.target === cur) clr(); };
    rootEl.addEventListener('pointerdown', dn, { passive: true });
    rootEl.addEventListener('pointerleave', lv, { passive: true, capture: true });
    addEventListener('pointerup', clr, { passive: true });
    addEventListener('pointercancel', clr, { passive: true });
    return () => { clr(); rootEl.removeEventListener('pointerdown', dn); rootEl.removeEventListener('pointerleave', lv, { capture: true }); removeEventListener('pointerup', clr); removeEventListener('pointercancel', clr); };
  }

  window.RustXSprings = Object.freeze({
    prefersReducedMotion: rm,
    getMotionMode,
    setMotionMode,
    isConstrained,
    duration,
    stepSpring,
    updateIndicator,
    staggerChildren,
    animateExit,
    cancelExit,
    bindScrollHeader,
    bindPress,
  });
})();
