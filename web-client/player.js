(() => {
    const canvas = document.getElementById('screen-canvas');
    const ctx = canvas.getContext('2d', { alpha: false });
    if (ctx) {
        ctx.imageSmoothingEnabled = false;
    }

    const viewport = document.getElementById('viewport');
    const controlBar = document.getElementById('control-bar');
    const btnToggleMenu = document.getElementById('btn-toggle-menu');
    const statusDot = document.getElementById('status-dot');
    const fpsBadge = document.getElementById('fps-badge');
    const resBadge = document.getElementById('res-badge');
    const btnAudio = document.getElementById('btn-audio');
    const audioVol = document.getElementById('audio-vol');
    const btnFiles = document.getElementById('btn-files');
    const btnPaste = document.getElementById('btn-paste');
    const btnAutofit = document.getElementById('btn-autofit');
    const btnQuality = document.getElementById('btn-quality');
    const btnMode = document.getElementById('btn-mode');
    const btnFullscreen = document.getElementById('btn-fullscreen');
    const btnLogout = document.getElementById('btn-logout');

    const filesDrawer = document.getElementById('files-drawer');
    const filesPathEl = document.getElementById('files-path');
    const filesListEl = document.getElementById('files-list');
    const btnFilesClose = document.getElementById('btn-files-close');
    const btnFilesUp = document.getElementById('btn-files-up');
    const btnFilesHome = document.getElementById('btn-files-home');
    const btnFilesDl = document.getElementById('btn-files-dl');
    const btnFilesRefresh = document.getElementById('btn-files-refresh');
    const btnFilesUpload = document.getElementById('btn-files-upload');
    const fileUploadInput = document.getElementById('file-upload-input');
    const dropOverlay = document.getElementById('drop-overlay');
    const dropLabel = document.getElementById('drop-label');
    const portalToast = document.getElementById('portal-toast');

    const pasteModal = document.getElementById('paste-modal');
    const pasteInput = document.getElementById('paste-input');
    const remoteClipWrap = document.getElementById('remote-clip-wrap');
    const remoteClipPreview = document.getElementById('remote-clip-preview');
    const btnClipCopy = document.getElementById('btn-clip-copy');
    const btnClipSync = document.getElementById('btn-clip-sync');
    const btnPasteSend = document.getElementById('btn-paste-send');
    const btnPasteCancel = document.getElementById('btn-paste-cancel');

    const loginModal = document.getElementById('login-modal');
    const loginForm = document.getElementById('login-form');
    const loginPassword = document.getElementById('login-password');
    const loginError = document.getElementById('login-error');

    const overlay = document.getElementById('overlay');
    const overlayMsg = document.getElementById('overlay-msg');

    let ws = null;
    let screenWidth = 1920;
    let screenHeight = 1080;
    let isFpsMode = false;
    let virtualX = 960;
    let virtualY = 540;
    let isFullscreen = false;
    let authRequired = false;
    let latestRemoteClip = '';
    let currentFilesDir = 'Downloads';
    let autoFitEnabled = false;
    let resizeDebounce = null;
    const qualityPresets = ['balanced', 'crisp', 'fast'];
    let presetIdx = 0;

    let isDecoding = false;
    let frameQueue = [];
    let frameCount = 0;
    let lastFpsUpdate = performance.now();

    let pendingMouseX = null;
    let pendingMouseY = null;
    let mouseScheduled = false;

    const keyMap = {
        'Escape': 9, 'Digit1': 10, 'Digit2': 11, 'Digit3': 12, 'Digit4': 13,
        'Digit5': 14, 'Digit6': 15, 'Digit7': 16, 'Digit8': 17, 'Digit9': 18,
        'Digit0': 19, 'Minus': 20, 'Equal': 21, 'Backspace': 22, 'Tab': 23,
        'KeyQ': 24, 'KeyW': 25, 'KeyE': 26, 'KeyR': 27, 'KeyT': 28, 'KeyY': 29,
        'KeyU': 30, 'KeyI': 31, 'KeyO': 32, 'KeyP': 33, 'BracketLeft': 34,
        'BracketRight': 35, 'Enter': 36, 'ControlLeft': 37, 'KeyA': 38,
        'KeyS': 39, 'KeyD': 40, 'KeyF': 41, 'KeyG': 42, 'KeyH': 43, 'KeyJ': 44,
        'KeyK': 45, 'KeyL': 46, 'Semicolon': 47, 'Quote': 48, 'Backquote': 49,
        'ShiftLeft': 50, 'Backslash': 51, 'KeyZ': 52, 'KeyX': 53, 'KeyC': 54,
        'KeyV': 55, 'KeyB': 56, 'KeyN': 57, 'KeyM': 58, 'Comma': 59,
        'Period': 60, 'Slash': 61, 'ShiftRight': 62, 'NumpadMultiply': 63,
        'AltLeft': 64, 'Space': 65, 'CapsLock': 66,
        'F1': 67, 'F2': 68, 'F3': 69, 'F4': 70, 'F5': 71, 'F6': 72,
        'F7': 73, 'F8': 74, 'F9': 75, 'F10': 76, 'NumLock': 77, 'ScrollLock': 78,
        'Numpad7': 79, 'Numpad8': 80, 'Numpad9': 81, 'NumpadSubtract': 82,
        'Numpad4': 83, 'Numpad5': 84, 'Numpad6': 85, 'NumpadAdd': 86,
        'Numpad1': 87, 'Numpad2': 88, 'Numpad3': 89, 'Numpad0': 90,
        'NumpadDecimal': 91, 'F11': 95, 'F12': 96, 'NumpadEnter': 104,
        'ControlRight': 105, 'NumpadDivide': 106, 'PrintScreen': 107, 'AltRight': 108,
        'Home': 110, 'ArrowUp': 111, 'PageUp': 112, 'ArrowLeft': 113,
        'ArrowRight': 114, 'End': 115, 'ArrowDown': 116, 'PageDown': 117,
        'Insert': 118, 'Delete': 119, 'Pause': 127, 'MetaLeft': 133,
        'MetaRight': 134, 'OSLeft': 133, 'OSRight': 134, 'ContextMenu': 135
    };

    let toastTimer = null;
    function showToast(msg, ms = 3200) {
        if (!portalToast) return;
        portalToast.textContent = msg;
        portalToast.classList.remove('hidden');
        clearTimeout(toastTimer);
        toastTimer = setTimeout(() => portalToast.classList.add('hidden'), ms);
    }

    function setBtnLabel(btn, text) {
        if (!btn) return;
        const lbl = btn.querySelector('.btn-label');
        if (lbl) lbl.textContent = text;
        else btn.textContent = text;
    }

    function connect() {
        const protocol = window.location.protocol === 'https:' ? 'wss:' : 'ws:';
        const wsUrl = `${protocol}//${window.location.host}/ws`;

        showOverlay('Connecting to remote desktop...');
        ws = new WebSocket(wsUrl);
        ws.binaryType = 'arraybuffer';

        ws.onopen = () => {
            hideOverlay();
            if (statusDot) statusDot.classList.add('live');
            if (fpsBadge) fpsBadge.textContent = 'Connected';
        };

        ws.onclose = async () => {
            if (statusDot) statusDot.classList.remove('live');
            if (fpsBadge) fpsBadge.textContent = 'Offline';
            if (authRequired) {
                try {
                    const st = await fetch('/api/auth/status').then(r => r.json());
                    if (st.enabled && !st.authenticated) {
                        hideOverlay();
                        showLoginModal();
                        return;
                    }
                } catch (e) {}
            }
            showOverlay('Disconnected. Reconnecting in 1s...');
            setTimeout(connect, 1000);
        };

        ws.onerror = () => ws.close();

        ws.onmessage = async (event) => {
            if (typeof event.data === 'string') {
                try {
                    const msg = JSON.parse(event.data);
                    if (msg.type === 'init') {
                        screenWidth = msg.width;
                        screenHeight = msg.height;
                        canvas.width = screenWidth;
                        canvas.height = screenHeight;
                        if (resBadge) resBadge.textContent = `${screenWidth}x${screenHeight}`;
                        virtualX = Math.floor(screenWidth / 2);
                        virtualY = Math.floor(screenHeight / 2);
                        if (msg.preset) {
                            const idx = qualityPresets.indexOf(msg.preset);
                            if (idx >= 0) {
                                presetIdx = idx;
                                setBtnLabel(btnQuality, capitalize(msg.preset));
                            }
                        }
                        if (msg.auth_enabled && btnLogout) {
                            btnLogout.classList.remove('hidden');
                        }
                    } else if (msg.type === 'cursor') {
                        if (!isFpsMode && msg.cursor) {
                            canvas.style.cursor = msg.cursor;
                        }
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
                        if (navigator.clipboard && navigator.clipboard.writeText && document.hasFocus()) {
                            navigator.clipboard.writeText(msg.text).catch(() => {});
                        }
                    }
                } catch (e) {}
            } else if (event.data instanceof ArrayBuffer) {
                const buf = event.data;
                if (buf.byteLength <= 8) return;
                const view = new DataView(buf);
                const x = view.getUint16(0, false);
                const y = view.getUint16(2, false);
                const w = view.getUint16(4, false);
                const h = view.getUint16(6, false);
                if (x === 0 && y === 0 && w === screenWidth && h === screenHeight) {
                    frameQueue.length = 0;
                } else if (frameQueue.length > 6) {
                    frameQueue.shift();
                }
                frameQueue.push({ x, y, w, h, blob: new Blob([buf.slice(8)], { type: 'image/jpeg' }) });
                if (!isDecoding) {
                    processFrames();
                }
            }
        };
    }

    async function processFrames() {
        isDecoding = true;
        while (frameQueue.length > 0) {
            const item = frameQueue.shift();
            try {
                const bitmap = await createImageBitmap(item.blob);
                ctx.drawImage(bitmap, item.x, item.y, item.w, item.h);
                bitmap.close();

                frameCount++;
                const now = performance.now();
                if (now - lastFpsUpdate >= 1000) {
                    const fps = Math.round((frameCount * 1000) / (now - lastFpsUpdate));
                    if (fpsBadge) fpsBadge.textContent = `${fps} FPS`;
                    frameCount = 0;
                    lastFpsUpdate = now;
                }
            } catch (e) {}
        }
        isDecoding = false;
    }

    // --- AUDIO STREAMING (STEREO IMA-ADPCM OVER WS) ---
    const IMA_INDEX_TABLE = [-1, -1, -1, -1, 2, 4, 6, 8, -1, -1, -1, -1, 2, 4, 6, 8];
    const IMA_STEP_TABLE = [
        7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66,
        73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408,
        449, 494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066,
        2272, 2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630,
        9493, 10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767
    ];

    let audioCtx = null;
    let gainNode = null;
    let audioWs = null;
    let audioEnabled = false;
    let nextPlayTime = 0;

    function decodeAdpcmNibble(nib, state) {
        const step = IMA_STEP_TABLE[state.index];
        let diff = step >> 3;
        if (nib & 4) diff += step;
        if (nib & 2) diff += step >> 1;
        if (nib & 1) diff += step >> 2;
        if (nib & 8) state.pred = Math.max(-32768, state.pred - diff);
        else state.pred = Math.min(32767, state.pred + diff);
        state.index = Math.max(0, Math.min(88, state.index + IMA_INDEX_TABLE[nib]));
        return state.pred / 32768.0;
    }

    function startAudio() {
        const Ctx = window.AudioContext || window.webkitAudioContext;
        if (!Ctx) {
            showToast('Web Audio API unsupported in this browser');
            return;
        }
        if (!audioCtx) {
            audioCtx = new Ctx({ sampleRate: 48000 });
            gainNode = audioCtx.createGain();
            gainNode.gain.value = (parseInt(audioVol.value, 10) || 85) / 100;
            gainNode.connect(audioCtx.destination);
        }
        if (audioCtx.state === 'suspended') {
            audioCtx.resume().catch(() => {});
        }
        nextPlayTime = audioCtx.currentTime + 0.05;

        const protocol = window.location.protocol === 'https:' ? 'wss:' : 'ws:';
        audioWs = new WebSocket(`${protocol}//${window.location.host}/ws/audio`);
        audioWs.binaryType = 'arraybuffer';
        audioWs.onmessage = (ev) => {
            if (!(ev.data instanceof ArrayBuffer) || ev.data.byteLength <= 12 || !audioCtx) return;
            const dv = new DataView(ev.data);
            if (dv.getUint8(0) !== 0xA1) return;
            const rate = dv.getUint16(1, false);
            const lState = { pred: dv.getInt16(4, true), index: Math.min(88, dv.getUint8(6)) };
            const rState = { pred: dv.getInt16(8, true), index: Math.min(88, dv.getUint8(10)) };
            const nRest = ev.data.byteLength - 12;
            const totalSamples = 1 + nRest;
            const buf = audioCtx.createBuffer(2, totalSamples, rate);
            const chL = buf.getChannelData(0);
            const chR = buf.getChannelData(1);
            chL[0] = lState.pred / 32768.0;
            chR[0] = rState.pred / 32768.0;
            const bytes = new Uint8Array(ev.data, 12);
            for (let i = 0; i < nRest; i++) {
                const b = bytes[i];
                chL[i + 1] = decodeAdpcmNibble(b & 0x0f, lState);
                chR[i + 1] = decodeAdpcmNibble((b >> 4) & 0x0f, rState);
            }
            const now = audioCtx.currentTime;
            if (nextPlayTime < now || nextPlayTime > now + 0.25) {
                nextPlayTime = now + 0.035;
            }
            const src = audioCtx.createBufferSource();
            src.buffer = buf;
            src.connect(gainNode);
            src.start(nextPlayTime);
            nextPlayTime += buf.duration;
        };
        audioEnabled = true;
        btnAudio.classList.add('active');
        setBtnLabel(btnAudio, 'Audio ON');
        audioVol.classList.remove('hidden');
    }

    function stopAudio() {
        audioEnabled = false;
        if (audioWs) {
            try { audioWs.close(); } catch (e) {}
            audioWs = null;
        }
        btnAudio.classList.remove('active');
        setBtnLabel(btnAudio, 'Muted');
        audioVol.classList.add('hidden');
    }

    if (btnAudio) {
        btnAudio.addEventListener('click', () => {
            if (audioEnabled) stopAudio();
            else startAudio();
            collapseMenu();
        });
    }
    if (audioVol) {
        audioVol.addEventListener('input', () => {
            if (gainNode) gainNode.gain.value = (parseInt(audioVol.value, 10) || 0) / 100;
        });
    }

    // --- BINARY & JSON INPUT HELPERS ---
    const mouseMoveBuf = new Uint8Array(5);
    const btnKeyBuf = new Uint8Array(3);

    function sendInput(payload) {
        if (ws && ws.readyState === WebSocket.OPEN) {
            ws.send(JSON.stringify(payload));
        }
    }

    function sendMouseMoveBin(x, y) {
        if (!ws || ws.readyState !== WebSocket.OPEN) return;
        const cx = Math.max(0, Math.min(65535, Math.round(x)));
        const cy = Math.max(0, Math.min(65535, Math.round(y)));
        mouseMoveBuf[0] = 1;
        mouseMoveBuf[1] = (cx >> 8) & 0xff;
        mouseMoveBuf[2] = cx & 0xff;
        mouseMoveBuf[3] = (cy >> 8) & 0xff;
        mouseMoveBuf[4] = cy & 0xff;
        ws.send(mouseMoveBuf);
    }

    function flushPendingMouse() {
        if (pendingMouseX !== null) {
            sendMouseMoveBin(pendingMouseX, pendingMouseY);
            pendingMouseX = null;
            pendingMouseY = null;
        }
    }

    function sendMouseButtonBin(btn, down) {
        flushPendingMouse();
        if (!ws || ws.readyState !== WebSocket.OPEN) return;
        btnKeyBuf[0] = 2;
        btnKeyBuf[1] = btn & 0xff;
        btnKeyBuf[2] = down ? 1 : 0;
        ws.send(btnKeyBuf);
    }

    function sendKeyBin(code, down) {
        if (!ws || ws.readyState !== WebSocket.OPEN) return;
        btnKeyBuf[0] = 3;
        btnKeyBuf[1] = code & 0xff;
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

    function showOverlay(msg) {
        if (overlay) {
            overlay.classList.remove('hidden');
            if (overlayMsg) overlayMsg.textContent = msg;
        }
    }

    function hideOverlay() {
        if (overlay) overlay.classList.add('hidden');
    }

    function getCanvasCoords(e) {
        const rect = canvas.getBoundingClientRect();
        const scaleX = screenWidth / rect.width;
        const scaleY = screenHeight / rect.height;
        const x = Math.max(0, Math.min(screenWidth - 1, Math.round((e.clientX - rect.left) * scaleX)));
        const y = Math.max(0, Math.min(screenHeight - 1, Math.round((e.clientY - rect.top) * scaleY)));
        return { x, y };
    }

    function isAnyModalOpen() {
        return (pasteModal && !pasteModal.classList.contains('hidden'))
            || (loginModal && !loginModal.classList.contains('hidden'));
    }

    // --- MOUSE & DRAG HANDLING ---
    let isMouseDown = false;

    window.addEventListener('mousemove', (e) => {
        if (isAnyModalOpen()) return;
        if (isFpsMode) {
            virtualX += e.movementX;
            virtualY += e.movementY;
            virtualX = Math.max(0, Math.min(screenWidth - 1, virtualX));
            virtualY = Math.max(0, Math.min(screenHeight - 1, virtualY));
            scheduleMouseMove(virtualX, virtualY);
        } else {
            const rect = canvas.getBoundingClientRect();
            const isInside = e.clientX >= rect.left && e.clientX <= rect.right &&
                             e.clientY >= rect.top && e.clientY <= rect.bottom;
            if (isInside || isMouseDown) {
                const coords = getCanvasCoords(e);
                virtualX = coords.x;
                virtualY = coords.y;
                scheduleMouseMove(virtualX, virtualY);
            }
        }
    });

    canvas.addEventListener('mousedown', (e) => {
        e.preventDefault();
        canvas.focus();
        isMouseDown = true;
        if (isFpsMode && document.pointerLockElement !== canvas) {
            canvas.requestPointerLock();
        }
        const btn = e.button === 0 ? 1 : (e.button === 1 ? 2 : (e.button === 2 ? 3 : 1));
        sendMouseButtonBin(btn, true);
    });

    window.addEventListener('mouseup', (e) => {
        if (!isMouseDown) return;
        isMouseDown = false;
        const btn = e.button === 0 ? 1 : (e.button === 1 ? 2 : (e.button === 2 ? 3 : 1));
        sendMouseButtonBin(btn, false);
    });

    window.addEventListener('blur', () => {
        isMouseDown = false;
        for (let btn = 1; btn <= 5; btn++) {
            sendMouseButtonBin(btn, false);
        }
        for (const code of activeKeys) {
            sendKeyBin(code, false);
        }
        activeKeys.clear();
    });

    canvas.addEventListener('wheel', (e) => {
        e.preventDefault();
        const btn = e.deltaY < 0 ? 4 : 5;
        sendMouseButtonBin(btn, true);
        setTimeout(() => sendMouseButtonBin(btn, false), 25);
    }, { passive: false });

    canvas.addEventListener('contextmenu', (e) => e.preventDefault());

    // --- PLAIN KEY FORWARDING (ZERO SHORTCUT COMBOS) ---
    const activeKeys = new Set();

    window.addEventListener('keydown', (e) => {
        if (isAnyModalOpen()) return;
        if (document.activeElement === canvas) {
            if (['Tab', 'ArrowUp', 'ArrowDown', 'Space', 'Backspace'].includes(e.code)) {
                e.preventDefault();
            }
        }
        const code = keyMap[e.code];
        if (code) {
            activeKeys.add(code);
            sendKeyBin(code, true);
        }
    });

    window.addEventListener('keyup', (e) => {
        if (isAnyModalOpen()) return;
        const code = keyMap[e.code];
        if (code) {
            activeKeys.delete(code);
            sendKeyBin(code, false);
        }
    });

    // --- FPS MODE ---
    function toggleFpsMode() {
        isFpsMode = !isFpsMode;
        if (isFpsMode) {
            canvas.classList.add('fps-mode');
            btnMode.classList.add('active');
            setBtnLabel(btnMode, 'FPS Lock');
            canvas.requestPointerLock();
        } else {
            canvas.classList.remove('fps-mode');
            btnMode.classList.remove('active');
            setBtnLabel(btnMode, 'Desktop');
            if (document.pointerLockElement) document.exitPointerLock();
        }
        collapseMenu();
    }

    if (btnMode) btnMode.addEventListener('click', toggleFpsMode);
    document.addEventListener('pointerlockchange', () => {
        if (document.pointerLockElement !== canvas && isFpsMode) {
            toggleFpsMode();
        }
    });

    // --- QUALITY PRESET CYCLING ---
    function capitalize(s) {
        return s ? s.charAt(0).toUpperCase() + s.slice(1) : '';
    }
    if (btnQuality) {
        btnQuality.addEventListener('click', () => {
            presetIdx = (presetIdx + 1) % qualityPresets.length;
            const preset = qualityPresets[presetIdx];
            setBtnLabel(btnQuality, capitalize(preset));
            sendInput({ type: 'set_quality', preset });
            showToast(`Stream quality: ${capitalize(preset)}`, 1800);
            collapseMenu();
        });
    }

    // --- AUTO-FIT LIVE RESIZE ---
    function triggerAutoFitResize() {
        if (!autoFitEnabled) return;
        const w = Math.max(800, Math.min(3840, (window.innerWidth & ~1)));
        const h = Math.max(600, Math.min(2160, (window.innerHeight & ~1)));
        if (w !== screenWidth || h !== screenHeight) {
            sendInput({ type: 'resize', width: w, height: h });
        }
    }

    if (btnAutofit) {
        btnAutofit.addEventListener('click', () => {
            autoFitEnabled = !autoFitEnabled;
            btnAutofit.classList.toggle('active', autoFitEnabled);
            if (autoFitEnabled) {
                triggerAutoFitResize();
                showToast('Auto-Fit desktop resize enabled', 2200);
            } else {
                showToast('Auto-Fit disabled', 1800);
            }
            collapseMenu();
        });
    }

    window.addEventListener('resize', () => {
        if (!autoFitEnabled) return;
        clearTimeout(resizeDebounce);
        resizeDebounce = setTimeout(triggerAutoFitResize, 350);
    });

    // --- FULLSCREEN ---
    async function toggleFullscreen() {
        if (!document.fullscreenElement) {
            try {
                await document.documentElement.requestFullscreen();
                isFullscreen = true;
                btnToggleMenu.classList.add('active');
                btnFullscreen.classList.add('active');
                setBtnLabel(btnFullscreen, 'Exit Fullscreen');
            } catch (err) {}
        } else {
            try {
                if (document.exitFullscreen) await document.exitFullscreen();
                isFullscreen = false;
                btnToggleMenu.classList.remove('active');
                btnFullscreen.classList.remove('active');
                setBtnLabel(btnFullscreen, 'Fullscreen');
            } catch (err) {}
        }
        collapseMenu();
    }

    document.addEventListener('fullscreenchange', () => {
        isFullscreen = !!document.fullscreenElement;
        if (!isFullscreen) {
            btnToggleMenu.classList.remove('active');
            btnFullscreen.classList.remove('active');
            setBtnLabel(btnFullscreen, 'Fullscreen');
            for (const code of activeKeys) sendKeyBin(code, false);
            activeKeys.clear();
        } else {
            btnToggleMenu.classList.add('active');
            btnFullscreen.classList.add('active');
            setBtnLabel(btnFullscreen, 'Exit Fullscreen');
        }
    });
    if (btnFullscreen) btnFullscreen.addEventListener('click', toggleFullscreen);

    // --- COLLAPSIBLE FLOATING BAR ---
    let collapseTimer = null;
    function expandMenu() {
        clearTimeout(collapseTimer);
        if (controlBar) controlBar.classList.remove('collapsed');
    }
    function collapseMenu() {
        clearTimeout(collapseTimer);
        collapseTimer = setTimeout(() => {
            if (controlBar && !isAnyModalOpen() && (!filesDrawer || filesDrawer.classList.contains('hidden'))) {
                controlBar.classList.add('collapsed');
            }
        }, 2500);
    }

    if (btnToggleMenu) {
        btnToggleMenu.addEventListener('click', (e) => {
            e.stopPropagation();
            if (controlBar.classList.contains('collapsed')) expandMenu();
            else controlBar.classList.add('collapsed');
        });
    }
    if (controlBar) {
        controlBar.addEventListener('mouseenter', expandMenu);
        controlBar.addEventListener('mouseleave', collapseMenu);
    }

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
            const url = `/api/files?dir=${encodeURIComponent(currentFilesDir)}`;
            const res = await fetch(url);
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

                const meta = document.createElement('div');
                meta.className = 'file-meta';
                const nameEl = document.createElement('div');
                nameEl.className = entry.is_dir ? 'file-name dir' : 'file-name';
                nameEl.textContent = entry.is_dir ? `${entry.name}/` : entry.name;
                if (entry.is_dir) {
                    const nextRel = currentFilesDir ? `${currentFilesDir}/${entry.name}` : entry.name;
                    nameEl.addEventListener('click', () => loadFiles(nextRel));
                }
                const subEl = document.createElement('div');
                subEl.className = 'file-sub';
                subEl.textContent = entry.is_dir ? 'Directory' : fmtBytes(entry.size);
                meta.append(nameEl, subEl);

                const acts = document.createElement('div');
                acts.className = 'file-actions';
                const relPath = currentFilesDir ? `${currentFilesDir}/${entry.name}` : entry.name;

                if (entry.is_dir) {
                    const openBtn = document.createElement('button');
                    openBtn.className = 'btn-xs';
                    openBtn.textContent = 'Open';
                    openBtn.addEventListener('click', () => loadFiles(relPath));
                    acts.appendChild(openBtn);
                } else {
                    const dlBtn = document.createElement('button');
                    dlBtn.className = 'btn-xs';
                    dlBtn.textContent = 'Download';
                    dlBtn.addEventListener('click', () => {
                        const a = document.createElement('a');
                        a.href = `/api/files/download?path=${encodeURIComponent(relPath)}`;
                        a.download = entry.name;
                        document.body.appendChild(a);
                        a.click();
                        a.remove();
                    });
                    const delBtn = document.createElement('button');
                    delBtn.className = 'btn-xs btn-danger';
                    delBtn.textContent = 'Delete';
                    delBtn.addEventListener('click', async () => {
                        const r = await fetch(`/api/files?path=${encodeURIComponent(relPath)}`, { method: 'DELETE' });
                        if (r.ok) {
                            showToast(`Deleted ${entry.name}`);
                            loadFiles(currentFilesDir);
                        }
                    });
                    acts.append(dlBtn, delBtn);
                }
                row.append(meta, acts);
                filesListEl.appendChild(row);
            }
        } catch (e) {}
    }

    async function uploadFileList(fileList, targetDir) {
        const destDir = targetDir ?? 'Downloads';
        for (const file of fileList) {
            showToast(`Uploading ${file.name} (${fmtBytes(file.size)})...`, 60000);
            try {
                const res = await fetch(`/api/files/upload?dir=${encodeURIComponent(destDir)}`, {
                    method: 'POST',
                    headers: { 'X-Filename': encodeURIComponent(file.name) },
                    body: file,
                });
                const json = await res.json();
                if (res.ok && json.ok) {
                    showToast(`Uploaded ${json.name} -> ~/${json.dir || ''}`);
                } else {
                    showToast(`Upload failed: ${json.error || res.status}`);
                }
            } catch (err) {
                showToast(`Upload error: ${err}`);
            }
        }
        if (filesDrawer && !filesDrawer.classList.contains('hidden')) {
            loadFiles(currentFilesDir);
        }
    }

    if (btnFiles) {
        btnFiles.addEventListener('click', () => {
            const opening = filesDrawer.classList.contains('hidden');
            filesDrawer.classList.toggle('hidden', !opening);
            btnFiles.classList.toggle('active', opening);
            if (opening) loadFiles(currentFilesDir);
            else collapseMenu();
        });
    }
    if (btnFilesClose) {
        btnFilesClose.addEventListener('click', () => {
            filesDrawer.classList.add('hidden');
            btnFiles.classList.remove('active');
            collapseMenu();
        });
    }
    if (btnFilesUp) {
        btnFilesUp.addEventListener('click', () => {
            const parts = currentFilesDir ? currentFilesDir.split('/').filter(Boolean) : [];
            parts.pop();
            loadFiles(parts.join('/'));
        });
    }
    if (btnFilesHome) btnFilesHome.addEventListener('click', () => loadFiles(''));
    if (btnFilesDl) btnFilesDl.addEventListener('click', () => loadFiles('Downloads'));
    if (btnFilesRefresh) btnFilesRefresh.addEventListener('click', () => loadFiles(currentFilesDir));
    if (btnFilesUpload) btnFilesUpload.addEventListener('click', () => fileUploadInput.click());
    if (fileUploadInput) {
        fileUploadInput.addEventListener('change', () => {
            if (fileUploadInput.files && fileUploadInput.files.length) {
                uploadFileList(fileUploadInput.files, currentFilesDir);
                fileUploadInput.value = '';
            }
        });
    }

    let dragDepth = 0;
    viewport.addEventListener('dragenter', (e) => {
        e.preventDefault();
        dragDepth++;
        if (dropLabel) {
            const dir = filesDrawer && !filesDrawer.classList.contains('hidden') ? currentFilesDir : 'Downloads';
            dropLabel.textContent = `Drop files to upload to ~/${dir || ''}`;
        }
        dropOverlay.classList.remove('hidden');
    });
    viewport.addEventListener('dragover', (e) => e.preventDefault());
    viewport.addEventListener('dragleave', (e) => {
        e.preventDefault();
        dragDepth = Math.max(0, dragDepth - 1);
        if (dragDepth === 0) dropOverlay.classList.add('hidden');
    });
    viewport.addEventListener('drop', (e) => {
        e.preventDefault();
        dragDepth = 0;
        dropOverlay.classList.add('hidden');
        if (e.dataTransfer && e.dataTransfer.files && e.dataTransfer.files.length) {
            const dir = filesDrawer && !filesDrawer.classList.contains('hidden') ? currentFilesDir : 'Downloads';
            uploadFileList(e.dataTransfer.files, dir);
        }
    });

    // --- TWO-WAY CLIPBOARD MODAL ---
    if (btnPaste) {
        btnPaste.addEventListener('click', async () => {
            pasteModal.classList.remove('hidden');
            pasteInput.value = '';
            if (latestRemoteClip) {
                remoteClipPreview.textContent = latestRemoteClip;
                remoteClipWrap.classList.remove('hidden');
            }
            if (navigator.clipboard && navigator.clipboard.readText) {
                try {
                    const txt = await navigator.clipboard.readText();
                    if (txt) pasteInput.value = txt;
                } catch (e) {}
            }
            pasteInput.focus();
        });
    }
    if (btnClipCopy) {
        btnClipCopy.addEventListener('click', async () => {
            if (latestRemoteClip && navigator.clipboard && navigator.clipboard.writeText) {
                try {
                    await navigator.clipboard.writeText(latestRemoteClip);
                    showToast('Copied container clipboard to browser');
                    return;
                } catch (e) {}
            }
            pasteInput.value = latestRemoteClip;
            pasteInput.select();
        });
    }
    if (btnPasteCancel) {
        btnPasteCancel.addEventListener('click', () => {
            pasteModal.classList.add('hidden');
            canvas.focus();
        });
    }
    if (btnClipSync) {
        btnClipSync.addEventListener('click', () => {
            const text = pasteInput.value;
            if (text) {
                sendInput({ type: 'clipboard_set', text });
                showToast('Synced to container clipboard');
            }
            pasteModal.classList.add('hidden');
            canvas.focus();
        });
    }
    if (btnPasteSend) {
        btnPasteSend.addEventListener('click', () => {
            const text = pasteInput.value;
            if (text) sendInput({ type: 'paste', text });
            pasteModal.classList.add('hidden');
            canvas.focus();
        });
    }

    // --- AUTH LOGIN / LOGOUT ---
    function showLoginModal() {
        loginError.classList.add('hidden');
        loginModal.classList.remove('hidden');
        loginPassword.value = '';
        loginPassword.focus();
    }

    if (loginForm) {
        loginForm.addEventListener('submit', async (e) => {
            e.preventDefault();
            loginError.classList.add('hidden');
            try {
                const res = await fetch('/api/auth/login', {
                    method: 'POST',
                    headers: { 'Content-Type': 'application/json' },
                    body: JSON.stringify({ password: loginPassword.value }),
                });
                const json = await res.json();
                if (res.ok && json.ok) {
                    loginModal.classList.add('hidden');
                    if (btnLogout) btnLogout.classList.remove('hidden');
                    connect();
                } else {
                    loginError.textContent = json.error || 'Authentication failed';
                    loginError.classList.remove('hidden');
                }
            } catch (err) {
                loginError.textContent = 'Connection failed';
                loginError.classList.remove('hidden');
            }
        });
    }

    if (btnLogout) {
        btnLogout.addEventListener('click', async () => {
            try { await fetch('/api/auth/logout', { method: 'POST' }); } catch (e) {}
            stopAudio();
            if (ws) ws.close();
            showLoginModal();
        });
    }

    async function boot() {
        try {
            const st = await fetch('/api/auth/status').then(r => r.json());
            authRequired = !!st.enabled;
            if (st.enabled && btnLogout) btnLogout.classList.remove('hidden');
            if (st.enabled && !st.authenticated) {
                showLoginModal();
                return;
            }
        } catch (e) {}
        connect();
    }

    boot();
})();
