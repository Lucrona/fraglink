/* In-app confirm / alert / prompt, shared by the main window and Options.
   tauri-plugin-dialog swaps the browser's blocking dialogs for async ones, so a
   synchronous "are you sure?" check never stops anything. Always await these.
   One dialog at a time: a confirm or prompt asked for while another is open is
   answered "cancel"; alerts wait their turn so no error message is lost. */
(() => {
  'use strict';
  const GUARD_MS = 400; // a double-click on the trigger must not answer the dialog
  let open = null;
  const waiting = []; // alerts only

  function el(tag, cls, text) {
    const n = document.createElement(tag);
    if (cls) n.className = cls;
    if (text !== undefined) n.textContent = text;
    return n;
  }

  // the second click of a double-click on OK/Cancel must not land on whatever was underneath
  function swallowSecondClick() {
    const stop = e => { if (e.detail > 1) { e.preventDefault(); e.stopPropagation(); } };
    window.addEventListener('click', stop, true);
    setTimeout(() => window.removeEventListener('click', stop, true), GUARD_MS);
  }

  function show(type, message, okLabel) {
    return new Promise(resolve => {
      const back = document.activeElement, openedAt = performance.now();
      // the main window has its own themed button class; Options styles plain buttons
      const btnClass = document.body.classList.contains('skin-dark') ? 'dk-btn' : '';
      const modal = el('div', 'confirm-modal'), box = el('div', 'confirm-box'), actions = el('div', 'confirm-actions');
      box.setAttribute('role', type === 'prompt' ? 'dialog' : 'alertdialog');
      box.setAttribute('aria-modal', 'true');
      box.setAttribute('aria-label', String(message));
      box.appendChild(el('p', '', String(message)));
      let input = null;
      if (type === 'prompt') {
        input = el('input', 'confirm-input');
        input.type = 'text'; input.maxLength = 64; input.spellcheck = false;
        box.appendChild(input);
      }
      const button = label => { const b = el('button', btnClass, label); b.type = 'button'; actions.appendChild(b); return b; };
      const cancel = type === 'alert' ? null : button('Cancel');
      const ok = button(okLabel);
      box.appendChild(actions); modal.appendChild(box);
      const stops = [input, cancel, ok].filter(Boolean);
      const first = input || cancel || ok;

      let done = false;
      const finish = yes => {
        if (done) return;
        done = true;
        window.removeEventListener('keydown', onKey, true);
        document.removeEventListener('focusin', onFocus, true);
        modal.remove();
        open = null;
        if (back && back.isConnected && back.focus) back.focus();
        resolve(type === 'confirm' ? yes : type === 'prompt' ? (yes ? input.value : null) : undefined);
        const next = waiting.shift();
        if (next) next();
      };
      // Capture on window: the page's own Escape / Enter shortcuts must not see keys meant for us.
      const onKey = e => {
        e.stopImmediatePropagation();
        if (e.key === 'Escape') { e.preventDefault(); finish(false); } else if (e.key === 'Tab') {
          e.preventDefault();
          const i = stops.indexOf(document.activeElement), step = e.shiftKey ? -1 : 1;
          stops[i < 0 ? 0 : (i + step + stops.length) % stops.length].focus();
        } else if (e.key === 'Enter') {
          // a focused button clicks itself; Enter anywhere else never confirms
          if (e.repeat || e.isComposing) e.preventDefault();
          else if (input && document.activeElement === input) { e.preventDefault(); finish(true); } else if (document.activeElement !== ok && document.activeElement !== cancel) {
            e.preventDefault();
            if (type === 'alert') finish(false);
          }
        }
      };
      const onFocus = e => { if (!modal.contains(e.target)) first.focus(); };
      modal.addEventListener('click', e => {
        e.stopPropagation();
        // detail is 0 for keyboard clicks, which need no guard
        if (e.detail > 1 || (e.detail === 1 && performance.now() - openedAt < GUARD_MS)) return;
        if (e.target === ok) { swallowSecondClick(); finish(true); } else if (e.target === cancel || (e.target === modal && type !== 'alert')) { swallowSecondClick(); finish(false); }
      });

      open = { type, message };
      window.addEventListener('keydown', onKey, true);
      document.addEventListener('focusin', onFocus, true);
      document.body.appendChild(modal);
      first.focus();
    });
  }

  const queued = new Map(); // message -> promise, so a repeated error shows once
  function alert(message) {
    const text = String(message);
    if (queued.has(text)) return queued.get(text);
    const run = () => show('alert', text, 'OK');
    const p = (open ? new Promise(resolve => waiting.push(() => run().then(resolve))) : run())
      .then(() => { queued.delete(text); });
    queued.set(text, p);
    return p;
  }

  window.FLDialog = {
    confirm: (message, { okLabel = 'Confirm' } = {}) => open ? Promise.resolve(false) : show('confirm', message, okLabel),
    alert,
    prompt: (message, { okLabel = 'OK' } = {}) => open ? Promise.resolve(null) : show('prompt', message, okLabel),
  };
})();
