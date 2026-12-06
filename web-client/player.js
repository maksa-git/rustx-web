(() => {
    const canvas = document.getElementById('screen-canvas');
    const ctx = canvas.getContext('2d', { alpha: false });
    if (ctx) {
        ctx.imageSmoothingEnabled = false;
    }

    const controlBar = document.getElementById('control-bar');
    const btnToggleMenu = document.getElementById('btn-toggle-menu');
    const statusDot = document.getElementById('status-dot');
    const fpsBadge = document.getElementById('fps-badge');
    const resBadge = document.getElementById('res-badge');
    const btnMode = document.getElementById('btn-mode');
    const btnFullscreen = document.getElementById('btn-fullscreen');
    const btnPaste = document.getElementById('btn-paste');
    const pasteModal = document.getElementById('paste-modal');
    const pasteInput = document.getElementById('paste-input');
    const btnPasteSend = document.getElementById('btn-paste-send');
    const btnPasteCancel = document.getElementById('btn-paste-cancel');
    const overlay = document.getElementById('overlay');
    const overlayMsg = document.getElementById('overlay-msg');

    let ws = null;
    let screenWidth = 1920;
    let screenHeight = 1080;
    let isFpsMode = false;
    let virtualX = 960;
    let virtualY = 540;
    let isFullscreen = false;

    // Zero-latency dirty-rect decode queue
    let isDecoding = false;
    let frameQueue = [];

    let frameCount = 0;
    let lastFpsUpdate = performance.now();

    // Mouse movement throttling (aligned to display refresh rate)
    let pendingMouseX = null;
    let pendingMouseY = null;
    let mouseScheduled = false;

    // Moonlight-grade Full Linux/X11 Keycode Map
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

        ws.onclose = () => {
            showOverlay('Disconnected. Reconnecting in 1s...');
            if (statusDot) statusDot.classList.remove('live');
            if (fpsBadge) fpsBadge.textContent = 'Offline';
            setTimeout(connect, 1000);
        };

        ws.onerror = () => {
            ws.close();
        };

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
                    } else if (msg.type === 'cursor') {
                        if (!isFpsMode && msg.cursor) {
                            canvas.style.cursor = msg.cursor;
                        }
                    } else if (msg.type === 'idle') {
                        if (fpsBadge) fpsBadge.textContent = '1 FPS (Idle)';
                        frameCount = 0;
                        lastFpsUpdate = performance.now();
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
                // If a full-screen frame arrives, discard stale queued partial frames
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

    // --- MOUSE & DRAG HANDLING ---
    let isMouseDown = false;

    window.addEventListener('mousemove', (e) => {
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

    // Mouse scroll wheel
    canvas.addEventListener('wheel', (e) => {
        e.preventDefault();
        const btn = e.deltaY < 0 ? 4 : 5;
        sendMouseButtonBin(btn, true);
        setTimeout(() => sendMouseButtonBin(btn, false), 25);
    }, { passive: false });

    // Block browser context menu for natural right-clicking
    canvas.addEventListener('contextmenu', (e) => e.preventDefault());

    // --- KEYBOARD HANDLING (MOONLIGHT-GRADE) ---
    const activeKeys = new Set();

    window.addEventListener('keydown', (e) => {
        if (pasteModal && !pasteModal.classList.contains('hidden')) return;

        // Ctrl+Alt+M: Toggle FPS Game Mode
        if (e.ctrlKey && e.altKey && e.code === 'KeyM') {
            e.preventDefault();
            toggleFpsMode();
            return;
        }

        // When in Fullscreen mode (activated via top menu), capture ALL shortcuts like Moonlight
        // (Alt+Tab, Super/Win, Ctrl+W, Ctrl+T, Tab, Escape, etc.)
        if (isFullscreen) {
            if (e.code !== 'F12') {
                e.preventDefault();
            }
        } else if (document.activeElement === canvas) {
            // In windowed mode (default capture), only prevent scrolling/navigation keys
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
        if (pasteModal && !pasteModal.classList.contains('hidden')) return;

        if (isFullscreen) {
            if (e.code !== 'F12') {
                e.preventDefault();
            }
        }

        const code = keyMap[e.code];
        if (code) {
            activeKeys.delete(code);
            sendKeyBin(code, false);
        }
    });

    function setBtnLabel(btn, text) {
        if (!btn) return;
        const lbl = btn.querySelector('.btn-label');
        if (lbl) {
            lbl.textContent = text;
        } else {
            btn.textContent = text;
        }
    }

    // --- FULLSCREEN & KEYBOARD LOCK API ---
    async function toggleFullscreen() {
        if (!document.fullscreenElement) {
            try {
                await document.documentElement.requestFullscreen();
                isFullscreen = true;
                if (btnToggleMenu) btnToggleMenu.classList.add('active');
                if (btnFullscreen) btnFullscreen.classList.add('active');
                setBtnLabel(btnFullscreen, 'Exit Fullscreen');

                // Activate Moonlight-style system keyboard lock (Chrome/Edge API)
                if (navigator.keyboard && navigator.keyboard.lock) {
                    await navigator.keyboard.lock();
                }
            } catch (err) {
                console.warn('Fullscreen request failed:', err);
            }
        } else {
            try {
                if (document.exitFullscreen) {
                    await document.exitFullscreen();
                }
                isFullscreen = false;
                if (btnToggleMenu) btnToggleMenu.classList.remove('active');
                if (btnFullscreen) btnFullscreen.classList.remove('active');
                setBtnLabel(btnFullscreen, 'Fullscreen');

                // Release keyboard lock back to browser default
                if (navigator.keyboard && navigator.keyboard.unlock) {
                    navigator.keyboard.unlock();
                }
            } catch (err) {
                console.warn('Exit fullscreen failed:', err);
            }
        }
        collapseMenu();
    }

    document.addEventListener('fullscreenchange', () => {
        isFullscreen = !!document.fullscreenElement;
        if (!isFullscreen) {
            if (btnToggleMenu) btnToggleMenu.classList.remove('active');
            if (btnFullscreen) btnFullscreen.classList.remove('active');
            setBtnLabel(btnFullscreen, 'Fullscreen');
            if (navigator.keyboard && navigator.keyboard.unlock) {
                navigator.keyboard.unlock();
            }
            // Release any keys held during fullscreen transition
            for (const code of activeKeys) {
                sendKeyBin(code, false);
            }
            activeKeys.clear();
        } else {
            if (btnToggleMenu) btnToggleMenu.classList.add('active');
            if (btnFullscreen) btnFullscreen.classList.add('active');
            setBtnLabel(btnFullscreen, 'Exit Fullscreen');
        }
    });

    btnFullscreen.addEventListener('click', toggleFullscreen);

    // --- TOP-RIGHT AUTO-HIDING COLLAPSIBLE MENU ---
    let collapseTimer = null;

    function expandMenu() {
        clearTimeout(collapseTimer);
        if (controlBar) controlBar.classList.remove('collapsed');
    }

    function collapseMenu() {
        clearTimeout(collapseTimer);
        collapseTimer = setTimeout(() => {
            if (controlBar && (!pasteModal || pasteModal.classList.contains('hidden'))) {
                controlBar.classList.add('collapsed');
            }
        }, 2200);
    }

    if (btnToggleMenu) {
        btnToggleMenu.addEventListener('click', (e) => {
            e.stopPropagation();
            if (controlBar.classList.contains('collapsed')) {
                expandMenu();
            } else {
                toggleFullscreen();
            }
        });
    }

    if (controlBar) {
        controlBar.addEventListener('mouseenter', expandMenu);
        controlBar.addEventListener('mouseleave', collapseMenu);
        controlBar.addEventListener('mousemove', expandMenu);
    }

    // Auto collapse on initial load
    collapseMenu();

    // --- FPS MODE TOGGLE ---
    function toggleFpsMode() {
        isFpsMode = !isFpsMode;
        if (isFpsMode) {
            setBtnLabel(btnMode, 'FPS Mode');
            if (btnMode) btnMode.classList.add('active');
            canvas.classList.add('fps-mode');
            canvas.requestPointerLock();
        } else {
            setBtnLabel(btnMode, 'Desktop');
            if (btnMode) btnMode.classList.remove('active');
            canvas.classList.remove('fps-mode');
            if (document.exitPointerLock) document.exitPointerLock();
        }
    }

    btnMode.addEventListener('click', toggleFpsMode);

    document.addEventListener('pointerlockchange', () => {
        if (document.pointerLockElement !== canvas && isFpsMode) {
            toggleFpsMode();
        }
    });

    // --- PASTE TEXT MODAL ---
    btnPaste.addEventListener('click', () => {
        pasteModal.classList.remove('hidden');
        pasteInput.value = '';
        pasteInput.focus();
    });

    btnPasteCancel.addEventListener('click', () => {
        pasteModal.classList.add('hidden');
        canvas.focus();
    });

    btnPasteSend.addEventListener('click', () => {
        const text = pasteInput.value;
        if (text) {
            sendInput({ type: 'paste', text });
        }
        pasteModal.classList.add('hidden');
        canvas.focus();
    });

    connect();
})();
