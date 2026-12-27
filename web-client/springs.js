/* CSP-safe zero-dep GPU spring helper (transform & opacity only). */
(() => {
  'use strict';
  const mq = window.matchMedia && matchMedia('(prefers-reduced-motion: reduce)');
  const ex = new WeakMap();
  const rm = () => !!(mq && mq.matches);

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
    if (!ind.dataset.placed || rm()) {
      ind.style.transition = 'none';
      ind.style.transform = tf;
      ind.style.opacity = '1';
      void ind.offsetWidth;
      ind.style.transition = '';
      ind.dataset.placed = '1';
    } else {
      ind.style.transform = tf;
      ind.style.opacity = '1';
    }
  }

  function staggerChildren(box, step = 28, max = 240) {
    if (!box) return;
    const red = rm();
    for (let i = 0; i < box.children.length; i++) {
      const el = box.children[i];
      if (red) {
        el.style.removeProperty('--stagger');
        el.style.removeProperty('--stagger-delay');
        el.classList.remove('spring-enter');
      } else {
        el.style.setProperty('--stagger', i);
        el.style.setProperty('--stagger-delay', Math.min(i * step, max) + 'ms');
        el.classList.remove('spring-enter');
        void el.offsetWidth;
        el.classList.add('spring-enter');
      }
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
    if (!el || rm()) {
      if (el) { cancelExit(el); cls && el.classList.remove(cls); delete el.dataset.closing; }
      return run();
    }
    cancelExit(el);
    const ms = o.duration || o.timeoutMs || 150;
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
      a = el.animate(
        [{ opacity: 1, transform: ft === 'none' ? 'translate3d(0,0,0) scale(1)' : ft },
         { opacity: 0, transform: o.transform || 'translate3d(0,6px,0) scale(0.96)' }],
        { duration: ms, easing: 'cubic-bezier(0.4,0,1,1)', fill: 'forwards' }
      );
      a.onfinish = end;
    }
    tid = setTimeout(end, ms + 60);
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

  function bindPress(root = document) {
    if (!root || rm()) return () => {};
    let cur = null;
    const sel = 'button,a.button,.btn-pill,.adw-pressable';
    const clr = () => { if (cur) { cur.classList.remove('is-pressed'); cur = null; } };
    const dn = (e) => { const t = e.target.closest?.(sel); if (!t || t.disabled) return; clr(); (cur = t).classList.add('is-pressed'); };
    const lv = (e) => { if (cur && e.target === cur) clr(); };
    root.addEventListener('pointerdown', dn, { passive: true });
    root.addEventListener('pointerleave', lv, { passive: true, capture: true });
    addEventListener('pointerup', clr, { passive: true });
    addEventListener('pointercancel', clr, { passive: true });
    return () => { clr(); root.removeEventListener('pointerdown', dn); root.removeEventListener('pointerleave', lv, { capture: true }); removeEventListener('pointerup', clr); removeEventListener('pointercancel', clr); };
  }

  window.RustXSprings = Object.freeze({ prefersReducedMotion: rm, updateIndicator, staggerChildren, animateExit, cancelExit, bindScrollHeader, bindPress });
})();
