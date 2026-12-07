(() => {
    const $ = (id) => document.getElementById(id);
    const on = (el, ev, fn, opts) => el && el.addEventListener(ev, fn, opts);
    const cap = (s) => (s ? s.charAt(0).toUpperCase() + s.slice(1) : '');
    const setLabel = (btn, text) => {
        if (!btn) return;
        const lbl = btn.querySelector('.btn-label');
        if (lbl) lbl.textContent = text;
        else btn.textContent = text;
    };
    const isHidden = (el) => !el || el.classList.contains('hidden');

    const canvas = $('screen-canvas');
    const ctx = canvas.getContext('2d', { alpha: false });
    if (ctx) ctx.imageSmoothingEnabled = false;

    const viewport = $('viewport');
    const controlBar = $('control-bar');
    const btnToggleMenu = $('btn-toggle-menu');
    const statusDot = $('status-dot');
    const fpsBadge = $('fps-badge');
    const resBadge = $('res-badge');
    const btnAudio = $('btn-audio');
    const audioVol = $('audio-vol');
    const btnFiles = $('btn-files');
    const btnPaste = $('btn-paste');
    const btnAutofit = $('btn-autofit');
    const btnQuality = $('btn-quality');
    const btnMode = $('btn-mode');
    const btnFullscreen = $('btn-fullscreen');
    const btnLogout = $('btn-logout');

    const filesDrawer = $('files-drawer');
    const filesPathEl = $('files-path');
    const filesListEl = $('files-list');
    const filesProgress = $('files-progress');
    const filesProgressFill = $('files-progress-fill');
    const fileUploadInput = $('file-upload-input');
    const dropOverlay = $('drop-overlay');
    const dropLabel = $('drop-label');
    const portalToast = $('portal-toast');

    const pasteModal = $('paste-modal');
    const pasteInput = $('paste-input');
    const remoteClipWrap = $('remote-clip-wrap');
    const remoteClipPreview = $('remote-clip-preview');

    const loginModal = $('login-modal');
    const loginPassword = $('login-password');
    const loginError = $('login-error');

    const overlay = $('overlay');
    const overlayMsg = $('overlay-msg');

    let ws = null;
    let screenWidth = 1920;
    let screenHeight = 1080;
    let isFpsMode = false;
    let virtualX = 960;
    let virtualY = 540;
    let authRequired = false;
    let latestRemoteClip = '';
    let currentFilesDir = 'Downloads';
    let autoFitEnabled = false;
    let resizeDebounce = null;
    const qualityPresets = ['balanced', 'crisp', 'fast'];
    let presetIdx = 0;

    let isDecoding = false;
    const frameQueue = [];
    let frameCount = 0;
    let lastFpsUpdate = performance.now();

    let pendingMouseX = null;
    let pendingMouseY = null;
    let mouseScheduled = false;
    let toastTimer = null;

    const keyMap = {
        Escape: 9, Digit1: 10, Digit2: 11, Digit3: 12, Digit4: 13,
        Digit5: 14, Digit6: 15, Digit7: 16, Digit8: 17, Digit9: 18,
        Digit0: 19, Minus: 20, Equal: 21, Backspace: 22, Tab: 23,
        KeyQ: 24, KeyW: 25, KeyE: 26, KeyR: 27, KeyT: 28, KeyY: 29,
        KeyU: 30, KeyI: 31, KeyO: 32, KeyP: 33, BracketLeft: 34,
        BracketRight: 35, Enter: 36, ControlLeft: 37, KeyA: 38,
        KeyS: 39, KeyD: 40, KeyF: 41, KeyG: 42, KeyH: 43, KeyJ: 44,
        KeyK: 45, KeyL: 46, Semicolon: 47, Quote: 48, Backquote: 49,
        ShiftLeft: 50, Backslash: 51, KeyZ: 52, KeyX: 53, KeyC: 54,
        KeyV: 55, KeyB: 56, KeyN: 57, KeyM: 58, Comma: 59,
        Period: 60, Slash: 61, ShiftRight: 62, NumpadMultiply: 63,
        AltLeft: 64, Space: 65, CapsLock: 66,
        F1: 67, F2: 68, F3: 69, F4: 70, F5: 71, F6: 72,
        F7: 73, F8: 74, F9: 75, F10: 76, NumLock: 77, ScrollLock: 78,
        Numpad7: 79, Numpad8: 80, Numpad9: 81, NumpadSubtract: 82,
        Numpad4: 83, Numpad5: 84, Numpad6: 85, NumpadAdd: 86,
        Numpad1: 87, Numpad2: 88, Numpad3: 89, Numpad0: 90,
        NumpadDecimal: 91, F11: 95, F12: 96, NumpadEnter: 104,
        ControlRight: 105, NumpadDivide: 106, PrintScreen: 107, AltRight: 108,
        Home: 110, ArrowUp: 111, PageUp: 112, ArrowLeft: 113,
        ArrowRight: 114, End: 115, ArrowDown: 116, PageDown: 117,
        Insert: 118, Delete: 119, Pause: 127, MetaLeft: 133,
        MetaRight: 134, OSLeft: 133, OSRight: 134, ContextMenu: 135,
    };

    const wsUrl = (path) => `${location.protocol === 'https:' ? 'wss:' : 'ws:'}//${location.host}${path}`;
    const isModalOpen = () => !isHidden(pasteModal) || !isHidden(loginModal);

    function showToast(msg, ms = 3200) {
        if (!portalToast) return;
        portalToast.textContent = msg;
        portalToast.classList.remove('hidden');
        clearTimeout(toastTimer);
        toastTimer = setTimeout(() => portalToast.classList.add('hidden'), ms);
    }

    function showOverlay(msg) {
        if (!overlay) return;
        overlay.classList.remove('hidden');
        if (overlayMsg) overlayMsg.textContent = msg;
    }

    const hideOverlay = () => overlay?.classList.add('hidden');

    function connect() {
        showOverlay('Connecting to remote desktop...');
        ws = new WebSocket(wsUrl('/ws'));
        ws.binaryType = 'arraybuffer';

        ws.onopen = () => {
            hideOverlay();
            statusDot?.classList.add('live');
            if (fpsBadge) fpsBadge.textContent = 'Connected';
        };

        ws.onclose = async () => {
            statusDot?.classList.remove('live');
            if (fpsBadge) fpsBadge.textContent = 'Offline';
            if (authRequired) {
                try {
                    const st = await fetch('/api/auth/status').then((r) => r.json());
                    if (st.enabled && !st.authenticated) {
                        hideOverlay();
                        showLoginModal();
                        return;
                    }
                } catch {}
            }
            showOverlay('Disconnected. Reconnecting in 1s...');
            setTimeout(connect, 1000);
        };

        ws.onerror = () => ws.close();

        ws.onmessage = ({ data }) => {
            if (typeof data === 'string') {
                handleServerText(data);
            } else if (data instanceof ArrayBuffer && data.byteLength > 8) {
                enqueueFrame(data);
            }
        };
    }

    function handleServerText(raw) {
        let msg;
        try { msg = JSON.parse(raw); } catch { return; }

        if (msg.type === 'init') {
            screenWidth = msg.width;
            screenHeight = msg.height;
            canvas.width = screenWidth;
            canvas.height = screenHeight;
            if (resBadge) resBadge.textContent = `${screenWidth}x${screenHeight}`;
            virtualX = Math.floor(screenWidth / 2);
            virtualY = Math.floor(screenHeight / 2);
            const idx = msg.preset ? qualityPresets.indexOf(msg.preset) : -1;
            if (idx >= 0) {
                presetIdx = idx;
                setLabel(btnQuality, cap(msg.preset));
            }
            if (msg.auth_enabled) btnLogout?.classList.remove('hidden');
        } else if (msg.type === 'cursor' && !isFpsMode && msg.cursor) {
            canvas.style.cursor = msg.cursor;
        } else if (msg.type === 'idle') {
            if (fpsBadge) fpsBadge.textContent = '1 FPS (Idle)';
            frameCount = 0;
            lastFpsUpdate = performance.now();
        } else if (msg.type === 'clipboard' && typeof msg.text === 'string') {
            latestRemoteClip = msg.text;
            if (remoteClipPreview && remoteClipWrap) {
                remoteClipPreview.textContent = msg.text;
                remoteClipWrap.classList.remove('hidden');
            }
            if (navigator.clipboard?.writeText && document.hasFocus()) {
                navigator.clipboard.writeText(msg.text).catch(() => {});
            }
        }
    }

    function enqueueFrame(buf) {
        const dv = new DataView(buf);
        const x = dv.getUint16(0, false);
        const y = dv.getUint16(2, false);
        const w = dv.getUint16(4, false);
        const h = dv.getUint16(6, false);
        if (x === 0 && y === 0 && w === screenWidth && h === screenHeight) frameQueue.length = 0;
        else if (frameQueue.length > 6) frameQueue.shift();
        frameQueue.push({ x, y, w, h, blob: new Blob([buf.slice(8)], { type: 'image/jpeg' }) });
        if (!isDecoding) processFrames();
    }

    async function processFrames() {
        isDecoding = true;
        while (frameQueue.length) {
            const item = frameQueue.shift();
            try {
                const bitmap = await createImageBitmap(item.blob);
                ctx.drawImage(bitmap, item.x, item.y, item.w, item.h);
                bitmap.close();
                frameCount++;
                const now = performance.now();
                if (now - lastFpsUpdate >= 1000) {
                    if (fpsBadge) fpsBadge.textContent = `${Math.round((frameCount * 1000) / (now - lastFpsUpdate))} FPS`;
                    frameCount = 0;
                    lastFpsUpdate = now;
                }
            } catch {}
        }
        isDecoding = false;
    }

    // --- AUDIO STREAMING (STEREO IMA-ADPCM OVER WS) ---
    const IMA_INDEX = [-1, -1, -1, -1, 2, 4, 6, 8, -1, -1, -1, -1, 2, 4, 6, 8];
    const IMA_STEP = [
        7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66,
        73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408,
        449, 494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066,
        2272, 2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630,
        9493, 10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767,
    ];

    let audioCtx = null;
    let gainNode = null;
    let audioWs = null;
    let audioEnabled = false;
    let nextPlayTime = 0;

    function decodeAdpcmNibble(nib, state) {
        const step = IMA_STEP[state.index];
        let diff = step >> 3;
        if (nib & 4) diff += step;
        if (nib & 2) diff += step >> 1;
        if (nib & 1) diff += step >> 2;
        state.pred = nib & 8 ? Math.max(-32768, state.pred - diff) : Math.min(32767, state.pred + diff);
        state.index = Math.max(0, Math.min(88, state.index + IMA_INDEX[nib]));
        return state.pred / 32768.0;
    }

    function startAudio() {
        const Ctx = window.AudioContext || window.webkitAudioContext;
        if (!Ctx) return showToast('Web Audio API unsupported in this browser');
        if (!audioCtx) {
            audioCtx = new Ctx({ sampleRate: 48000 });
            gainNode = audioCtx.createGain();
            gainNode.gain.value = (parseInt(audioVol?.value, 10) || 85) / 100;
            gainNode.connect(audioCtx.destination);
        }
        if (audioCtx.state === 'suspended') audioCtx.resume().catch(() => {});
        nextPlayTime = audioCtx.currentTime + 0.05;

        audioWs = new WebSocket(wsUrl('/ws/audio'));
        audioWs.binaryType = 'arraybuffer';
        audioWs.onmessage = ({ data }) => {
            if (!(data instanceof ArrayBuffer) || data.byteLength <= 12 || !audioCtx) return;
            const dv = new DataView(data);
            if (dv.getUint8(0) !== 0xA1) return;
            const rate = dv.getUint16(1, false);
            const lState = { pred: dv.getInt16(4, true), index: Math.min(88, dv.getUint8(6)) };
            const rState = { pred: dv.getInt16(8, true), index: Math.min(88, dv.getUint8(10)) };
            const nRest = data.byteLength - 12;
            const buf = audioCtx.createBuffer(2, 1 + nRest, rate);
            const chL = buf.getChannelData(0);
            const chR = buf.getChannelData(1);
            chL[0] = lState.pred / 32768.0;
            chR[0] = rState.pred / 32768.0;
            const bytes = new Uint8Array(data, 12);
            for (let i = 0; i < nRest; i++) {
                chL[i + 1] = decodeAdpcmNibble(bytes[i] & 0x0f, lState);
                chR[i + 1] = decodeAdpcmNibble((bytes[i] >> 4) & 0x0f, rState);
            }
            const now = audioCtx.currentTime;
            if (nextPlayTime < now || nextPlayTime > now + 0.25) nextPlayTime = now + 0.035;
            const src = audioCtx.createBufferSource();
            src.buffer = buf;
            src.connect(gainNode);
            src.start(nextPlayTime);
            nextPlayTime += buf.duration;
        };
        audioEnabled = true;
        btnAudio?.classList.add('active');
        setLabel(btnAudio, 'Audio ON');
        audioVol?.classList.remove('hidden');
    }

    function stopAudio() {
        audioEnabled = false;
        try { audioWs?.close(); } catch {}
        audioWs = null;
        btnAudio?.classList.remove('active');
        setLabel(btnAudio, 'Muted');
        audioVol?.classList.add('hidden');
    }

    on(btnAudio, 'click', () => {
        if (audioEnabled) stopAudio();
        else startAudio();
        collapseMenu();
    });
    on(audioVol, 'input', () => {
        if (gainNode) gainNode.gain.value = (parseInt(audioVol.value, 10) || 0) / 100;
    });

    // --- BINARY & JSON INPUT HELPERS ---
    const moveBuf = new Uint8Array(5);
    const btnKeyBuf = new Uint8Array(3);
    const sendInput = (payload) => ws?.readyState === WebSocket.OPEN && ws.send(JSON.stringify(payload));
    const clampU16 = (v) => Math.max(0, Math.min(65535, Math.round(v)));

    function sendMouseMoveBin(x, y) {
        if (ws?.readyState !== WebSocket.OPEN) return;
        const cx = clampU16(x);
        const cy = clampU16(y);
        moveBuf[0] = 1;
        moveBuf[1] = (cx >> 8) & 0xff;
        moveBuf[2] = cx & 0xff;
        moveBuf[3] = (cy >> 8) & 0xff;
        moveBuf[4] = cy & 0xff;
        ws.send(moveBuf);
    }

    function flushPendingMouse() {
        if (pendingMouseX !== null) {
            sendMouseMoveBin(pendingMouseX, pendingMouseY);
            pendingMouseX = pendingMouseY = null;
        }
    }

    function sendBin3(type, a, down) {
        if (type === 2) flushPendingMouse();
        if (ws?.readyState !== WebSocket.OPEN) return;
        btnKeyBuf[0] = type;
        btnKeyBuf[1] = a & 0xff;
        btnKeyBuf[2] = down ? 1 : 0;
        ws.send(btnKeyBuf);
    }

    function scheduleMouseMove(x, y) {
        pendingMouseX = x;
        pendingMouseY = y;
        if (!mouseScheduled) {
            mouseScheduled = true;
            requestAnimationFrame(() => {
                flushPendingMouse();
                mouseScheduled = false;
            });
        }
    }

    // --- POINTER & PLAIN KEY FORWARDING (ZERO KEY COMBOS) ---
    let isMouseDown = false;
    const activeKeys = new Set();
    const x11Btn = (b) => (b === 0 ? 1 : b === 1 ? 2 : b === 2 ? 3 : 1);

    on(window, 'mousemove', (e) => {
        if (isModalOpen()) return;
        if (isFpsMode) {
            virtualX = Math.max(0, Math.min(screenWidth - 1, virtualX + e.movementX));
            virtualY = Math.max(0, Math.min(screenHeight - 1, virtualY + e.movementY));
            scheduleMouseMove(virtualX, virtualY);
            return;
        }
        const rect = canvas.getBoundingClientRect();
        const inside = e.clientX >= rect.left && e.clientX <= rect.right && e.clientY >= rect.top && e.clientY <= rect.bottom;
        if (inside || isMouseDown) {
            virtualX = Math.max(0, Math.min(screenWidth - 1, Math.round(((e.clientX - rect.left) * screenWidth) / rect.width)));
            virtualY = Math.max(0, Math.min(screenHeight - 1, Math.round(((e.clientY - rect.top) * screenHeight) / rect.height)));
            scheduleMouseMove(virtualX, virtualY);
        }
    });

    on(canvas, 'mousedown', (e) => {
        e.preventDefault();
        canvas.focus();
        isMouseDown = true;
        if (isFpsMode && document.pointerLockElement !== canvas) canvas.requestPointerLock();
        sendBin3(2, x11Btn(e.button), true);
    });

    on(window, 'mouseup', (e) => {
        if (!isMouseDown) return;
        isMouseDown = false;
        sendBin3(2, x11Btn(e.button), false);
    });

    function releaseInputs() {
        isMouseDown = false;
        for (let b = 1; b <= 5; b++) sendBin3(2, b, false);
        for (const c of activeKeys) sendBin3(3, c, false);
        activeKeys.clear();
    }

    on(window, 'blur', releaseInputs);
    on(canvas, 'contextmenu', (e) => e.preventDefault());
    on(canvas, 'wheel', (e) => {
        e.preventDefault();
        const btn = e.deltaY < 0 ? 4 : 5;
        sendBin3(2, btn, true);
        setTimeout(() => sendBin3(2, btn, false), 25);
    }, { passive: false });

    on(window, 'keydown', (e) => {
        if (isModalOpen()) return;
        if (document.activeElement === canvas && ['Tab', 'ArrowUp', 'ArrowDown', 'Space', 'Backspace'].includes(e.code)) {
            e.preventDefault();
        }
        const code = keyMap[e.code];
        if (code) {
            activeKeys.add(code);
            sendBin3(3, code, true);
        }
    });

    on(window, 'keyup', (e) => {
        if (isModalOpen()) return;
        const code = keyMap[e.code];
        if (code) {
            activeKeys.delete(code);
            sendBin3(3, code, false);
        }
    });

    // --- FPS MODE, QUALITY PRESET, AUTO-FIT, FULLSCREEN, FLOATING BAR ---
    function toggleFpsMode() {
        isFpsMode = !isFpsMode;
        canvas.classList.toggle('fps-mode', isFpsMode);
        btnMode?.classList.toggle('active', isFpsMode);
        setLabel(btnMode, isFpsMode ? 'FPS Lock' : 'Desktop');
        if (isFpsMode) canvas.requestPointerLock();
        else if (document.pointerLockElement) document.exitPointerLock();
        collapseMenu();
    }

    on(btnMode, 'click', toggleFpsMode);
    on(document, 'pointerlockchange', () => {
        if (document.pointerLockElement !== canvas && isFpsMode) toggleFpsMode();
    });

    on(btnQuality, 'click', () => {
        presetIdx = (presetIdx + 1) % qualityPresets.length;
        const preset = qualityPresets[presetIdx];
        setLabel(btnQuality, cap(preset));
        sendInput({ type: 'set_quality', preset });
        showToast(`Stream quality: ${cap(preset)}`, 1800);
        collapseMenu();
    });

    function triggerAutoFitResize() {
        if (!autoFitEnabled) return;
        const w = Math.max(800, Math.min(3840, window.innerWidth & ~1));
        const h = Math.max(600, Math.min(2160, window.innerHeight & ~1));
        if (w !== screenWidth || h !== screenHeight) sendInput({ type: 'resize', width: w, height: h });
    }

    on(btnAutofit, 'click', () => {
        autoFitEnabled = !autoFitEnabled;
        btnAutofit.classList.toggle('active', autoFitEnabled);
        if (autoFitEnabled) triggerAutoFitResize();
        showToast(autoFitEnabled ? 'Auto-Fit desktop resize enabled' : 'Auto-Fit disabled', 2000);
        collapseMenu();
    });

    on(window, 'resize', () => {
        if (!autoFitEnabled) return;
        clearTimeout(resizeDebounce);
        resizeDebounce = setTimeout(triggerAutoFitResize, 350);
    });

    on(btnFullscreen, 'click', async () => {
        try {
            if (!document.fullscreenElement) await document.documentElement.requestFullscreen();
            else await document.exitFullscreen?.();
        } catch {}
        collapseMenu();
    });

    on(document, 'fullscreenchange', () => {
        const fs = !!document.fullscreenElement;
        btnToggleMenu?.classList.toggle('active', fs);
        btnFullscreen?.classList.toggle('active', fs);
        setLabel(btnFullscreen, fs ? 'Exit Fullscreen' : 'Fullscreen');
        if (!fs) {
            for (const c of activeKeys) sendBin3(3, c, false);
            activeKeys.clear();
        }
    });

    let collapseTimer = null;
    const expandMenu = () => {
        clearTimeout(collapseTimer);
        controlBar?.classList.remove('collapsed');
    };
    const collapseMenu = () => {
        clearTimeout(collapseTimer);
        collapseTimer = setTimeout(() => {
            if (controlBar && !isModalOpen() && isHidden(filesDrawer)) {
                controlBar.classList.add('collapsed');
            }
        }, 2500);
    };

    on(btnToggleMenu, 'click', (e) => {
        e.stopPropagation();
        if (controlBar.classList.contains('collapsed')) expandMenu();
        else controlBar.classList.add('collapsed');
    });
    on(controlBar, 'mouseenter', expandMenu);
    on(controlBar, 'mouseleave', collapseMenu);

    // --- FILES DRAWER & DRAG-AND-DROP ---
    function fmtBytes(n) {
        if (n < 1024) return `${n} B`;
        if (n < 1048576) return `${(n / 1024).toFixed(1)} KB`;
        if (n < 1073741824) return `${(n / 1048576).toFixed(1)} MB`;
        return `${(n / 1073741824).toFixed(2)} GB`;
    }

    async function loadFiles(dir) {
        currentFilesDir = dir ?? currentFilesDir;
        try {
            const res = await fetch(`/api/files?dir=${encodeURIComponent(currentFilesDir)}`);
            if (!res.ok) return;
            const data = await res.json();
            currentFilesDir = data.dir;
            filesPathEl.textContent = currentFilesDir ? `~/${currentFilesDir}` : '~';
            filesListEl.innerHTML = '';

            if (!data.entries.length) {
                const empty = document.createElement('div');
                empty.className = 'file-sub';
                empty.style.padding = '16px';
                empty.textContent = 'Folder is empty. Drag files onto desktop or click Upload.';
                filesListEl.appendChild(empty);
                return;
            }

            for (const entry of data.entries) {
                const row = document.createElement('div');
                row.className = 'file-row';
                const relPath = currentFilesDir ? `${currentFilesDir}/${entry.name}` : entry.name;

                const ico = document.createElement('span');
                ico.className = entry.is_dir ? 'file-icon dir' : 'file-icon';
                ico.innerHTML = entry.is_dir
                    ? '<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M22 19a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h5l2 3h9a2 2 0 0 1 2 2z"/></svg>'
                    : '<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z"/><polyline points="14 2 14 8 20 8"/></svg>';

                const meta = document.createElement('div');
                meta.className = 'file-meta';
                const nameEl = document.createElement('div');
                nameEl.className = entry.is_dir ? 'file-name dir' : 'file-name';
                nameEl.textContent = entry.is_dir ? `${entry.name}/` : entry.name;
                if (entry.is_dir) on(nameEl, 'click', () => loadFiles(relPath));
                const subEl = document.createElement('div');
                subEl.className = 'file-sub';
                subEl.textContent = entry.is_dir ? 'Directory' : fmtBytes(entry.size);
                meta.append(nameEl, subEl);

                const acts = document.createElement('div');
                acts.className = 'file-actions';
                if (entry.is_dir) {
                    const openBtn = document.createElement('button');
                    openBtn.className = 'btn-xs';
                    openBtn.textContent = 'Open';
                    on(openBtn, 'click', () => loadFiles(relPath));
                    acts.appendChild(openBtn);
                } else {
                    const dlBtn = document.createElement('button');
                    dlBtn.className = 'btn-xs';
                    dlBtn.textContent = 'Download';
                    on(dlBtn, 'click', () => {
                        const a = document.createElement('a');
                        a.href = `/api/files/download?path=${encodeURIComponent(relPath)}`;
                        a.download = entry.name;
                        document.body.append(a);
                        a.click();
                        a.remove();
                    });
                    const delBtn = document.createElement('button');
                    delBtn.className = 'btn-xs btn-danger';
                    delBtn.textContent = 'Delete';
                    on(delBtn, 'click', async () => {
                        const r = await fetch(`/api/files?path=${encodeURIComponent(relPath)}`, { method: 'DELETE' });
                        if (r.ok) {
                            showToast(`Deleted ${entry.name}`);
                            loadFiles(currentFilesDir);
                        }
                    });
                    acts.append(dlBtn, delBtn);
                }
                row.append(ico, meta, acts);
                filesListEl.appendChild(row);
            }
        } catch {}
    }

    function uploadSingleFile(file, targetDir) {
        return new Promise((resolve, reject) => {
            const xhr = new XMLHttpRequest();
            xhr.open('POST', `/api/files/upload?dir=${encodeURIComponent(targetDir)}`);
            xhr.setRequestHeader('X-Filename', encodeURIComponent(file.name));
            xhr.upload.onprogress = (ev) => {
                if (ev.lengthComputable && filesProgressFill) {
                    const pct = Math.min(100, Math.round((ev.loaded / ev.total) * 100));
                    filesProgressFill.style.width = `${pct}%`;
                }
            };
            xhr.onload = () => {
                try {
                    resolve({ ok: xhr.status >= 200 && xhr.status < 300, status: xhr.status, json: JSON.parse(xhr.responseText || '{}') });
                } catch {
                    resolve({ ok: false, status: xhr.status, json: {} });
                }
            };
            xhr.onerror = () => reject(new Error('Network error'));
            xhr.send(file);
        });
    }

    async function uploadFileList(fileList, targetDir = 'Downloads') {
        filesProgress?.classList.remove('hidden');
        for (const file of fileList) {
            if (filesProgressFill) filesProgressFill.style.width = '4%';
            showToast(`Uploading ${file.name} (${fmtBytes(file.size)})...`, 60000);
            try {
                const { ok, status, json } = await uploadSingleFile(file, targetDir);
                showToast(
                    ok && json.ok ? `Uploaded ${json.name} -> ~/${json.dir || ''}` : `Upload failed: ${json.error || status}`,
                );
            } catch (err) {
                showToast(`Upload error: ${err.message || err}`);
            }
        }
        filesProgress?.classList.add('hidden');
        if (filesProgressFill) filesProgressFill.style.width = '0%';
        if (!isHidden(filesDrawer)) loadFiles(currentFilesDir);
    }

    on(btnFiles, 'click', () => {
        const opening = isHidden(filesDrawer);
        filesDrawer?.classList.toggle('hidden', !opening);
        btnFiles.classList.toggle('active', opening);
        if (opening) loadFiles(currentFilesDir);
        else collapseMenu();
    });
    on($('btn-files-close'), 'click', () => {
        filesDrawer?.classList.add('hidden');
        btnFiles?.classList.remove('active');
        collapseMenu();
    });
    on($('btn-files-up'), 'click', () => {
        const parts = currentFilesDir ? currentFilesDir.split('/').filter(Boolean) : [];
        parts.pop();
        loadFiles(parts.join('/'));
    });
    on($('btn-files-home'), 'click', () => loadFiles(''));
    on($('btn-files-dl'), 'click', () => loadFiles('Downloads'));
    on($('btn-files-refresh'), 'click', () => loadFiles(currentFilesDir));
    on($('btn-files-upload'), 'click', () => fileUploadInput?.click());
    on(fileUploadInput, 'change', () => {
        if (fileUploadInput.files?.length) {
            uploadFileList(fileUploadInput.files, currentFilesDir);
            fileUploadInput.value = '';
        }
    });

    let dragDepth = 0;
    const dropDest = () => (!isHidden(filesDrawer) ? currentFilesDir : 'Downloads');
    on(viewport, 'dragenter', (e) => {
        e.preventDefault();
        dragDepth++;
        if (dropLabel) dropLabel.textContent = `Drop files to upload to ~/${dropDest()}`;
        dropOverlay?.classList.remove('hidden');
    });
    on(viewport, 'dragover', (e) => e.preventDefault());
    on(viewport, 'dragleave', (e) => {
        e.preventDefault();
        dragDepth = Math.max(0, dragDepth - 1);
        if (dragDepth === 0) dropOverlay?.classList.add('hidden');
    });
    on(viewport, 'drop', (e) => {
        e.preventDefault();
        dragDepth = 0;
        dropOverlay?.classList.add('hidden');
        if (e.dataTransfer?.files?.length) uploadFileList(e.dataTransfer.files, dropDest());
    });

    // --- TWO-WAY CLIPBOARD MODAL ---
    on(btnPaste, 'click', async () => {
        pasteModal?.classList.remove('hidden');
        pasteInput.value = '';
        if (latestRemoteClip) {
            remoteClipPreview.textContent = latestRemoteClip;
            remoteClipWrap.classList.remove('hidden');
        }
        try {
            const txt = await navigator.clipboard?.readText?.();
            if (txt) pasteInput.value = txt;
        } catch {}
        pasteInput.focus();
    });

    on($('btn-clip-copy'), 'click', async () => {
        try {
            if (latestRemoteClip && navigator.clipboard?.writeText) {
                await navigator.clipboard.writeText(latestRemoteClip);
                return showToast('Copied container clipboard to browser');
            }
        } catch {}
        pasteInput.value = latestRemoteClip;
        pasteInput.select();
    });

    const closePaste = () => {
        pasteModal?.classList.add('hidden');
        canvas.focus();
    };
    on($('btn-paste-cancel'), 'click', closePaste);
    on($('btn-clip-sync'), 'click', () => {
        if (pasteInput.value) {
            sendInput({ type: 'clipboard_set', text: pasteInput.value });
            showToast('Synced to container clipboard');
        }
        closePaste();
    });
    on($('btn-paste-send'), 'click', () => {
        if (pasteInput.value) sendInput({ type: 'paste', text: pasteInput.value });
        closePaste();
    });

    // --- AUTH LOGIN / LOGOUT ---
    function showLoginModal() {
        loginError?.classList.add('hidden');
        loginModal?.classList.remove('hidden');
        loginPassword.value = '';
        loginPassword.focus();
    }

    on($('login-form'), 'submit', async (e) => {
        e.preventDefault();
        loginError?.classList.add('hidden');
        try {
            const res = await fetch('/api/auth/login', {
                method: 'POST',
                headers: { 'Content-Type': 'application/json' },
                body: JSON.stringify({ password: loginPassword.value }),
            });
            const json = await res.json();
            if (res.ok && json.ok) {
                loginModal?.classList.add('hidden');
                btnLogout?.classList.remove('hidden');
                connect();
            } else {
                loginError.textContent = json.error || 'Authentication failed';
                loginError.classList.remove('hidden');
            }
        } catch {
            loginError.textContent = 'Connection failed';
            loginError.classList.remove('hidden');
        }
    });

    on(btnLogout, 'click', async () => {
        try { await fetch('/api/auth/logout', { method: 'POST' }); } catch {}
        stopAudio();
        ws?.close();
        showLoginModal();
    });

    (async () => {
        try {
            const st = await fetch('/api/auth/status').then((r) => r.json());
            authRequired = !!st.enabled;
            if (st.enabled) btnLogout?.classList.remove('hidden');
            if (st.enabled && !st.authenticated) return showLoginModal();
        } catch {}
        connect();
    })();
})();
