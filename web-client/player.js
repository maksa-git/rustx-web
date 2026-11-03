(() => {
    const canvas = document.getElementById('screen-canvas');
    const ctx = canvas.getContext('2d', { alpha: false });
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
    const controlBar = document.getElementById('control-bar');

    let ws = null;
    let screenWidth = 1920;
    let screenHeight = 1080;
    let isFpsMode = false;
    let virtualX = 960;
    let virtualY = 540;

    let frameCount = 0;
    let lastFpsUpdate = performance.now();

    // Keycode map: Browser event.code -> Linux/X11 standard keycode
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
        'Period': 60, 'Slash': 61, 'ShiftRight': 62, 'AltLeft': 64,
        'Space': 65, 'CapsLock': 66, 'F1': 67, 'F2': 68, 'F3': 69, 'F4': 70,
        'F5': 71, 'F6': 72, 'F7': 73, 'F8': 74, 'F9': 75, 'F10': 76,
        'NumLock': 77, 'ScrollLock': 78, 'F11': 95, 'F12': 96,
        'ControlRight': 105, 'AltRight': 108, 'Home': 110, 'ArrowUp': 111,
        'PageUp': 112, 'ArrowLeft': 113, 'ArrowRight': 114, 'End': 115,
        'ArrowDown': 116, 'PageDown': 117, 'Insert': 118, 'Delete': 119
    };

    function connect() {
        const protocol = window.location.protocol === 'https:' ? 'wss:' : 'ws:';
        const wsUrl = `${protocol}//${window.location.host}/ws`;

        showOverlay('Connecting to remote desktop...');
        ws = new WebSocket(wsUrl);
        ws.binaryType = 'blob';

        ws.onopen = () => {
            hideOverlay();
            if (statusDot) {
                statusDot.classList.add('live');
            }
            if (fpsBadge) fpsBadge.textContent = 'Connected';
        };

        ws.onclose = () => {
            showOverlay('Disconnected. Reconnecting in 1s...');
            if (statusDot) {
                statusDot.classList.remove('live');
            }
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
                    }
                } catch (e) {}
            } else if (event.data instanceof Blob) {
                try {
                    const bitmap = await createImageBitmap(event.data);
                    ctx.drawImage(bitmap, 0, 0, screenWidth, screenHeight);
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
        };
    }

    function sendInput(payload) {
        if (ws && ws.readyState === WebSocket.OPEN) {
            ws.send(JSON.stringify(payload));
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

    // Helper: Map browser client mouse position to exact canvas desktop coordinates
    function getCanvasCoords(e) {
        const rect = canvas.getBoundingClientRect();
        const scaleX = screenWidth / rect.width;
        const scaleY = screenHeight / rect.height;
        const x = Math.max(0, Math.min(screenWidth - 1, Math.round((e.clientX - rect.left) * scaleX)));
        const y = Math.max(0, Math.min(screenHeight - 1, Math.round((e.clientY - rect.top) * scaleY)));
        return { x, y };
    }

    // --- MOUSE HANDLING ---
    canvas.addEventListener('mousemove', (e) => {
        if (isFpsMode) {
            virtualX += e.movementX;
            virtualY += e.movementY;
            virtualX = Math.max(0, Math.min(screenWidth - 1, virtualX));
            virtualY = Math.max(0, Math.min(screenHeight - 1, virtualY));
            sendInput({ type: 'mouse_move', x: virtualX, y: virtualY });
        } else {
            const coords = getCanvasCoords(e);
            virtualX = coords.x;
            virtualY = coords.y;
            sendInput({ type: 'mouse_move', x: virtualX, y: virtualY });
        }
    });

    canvas.addEventListener('mousedown', (e) => {
        e.preventDefault();
        canvas.focus();
        if (isFpsMode && document.pointerLockElement !== canvas) {
            canvas.requestPointerLock();
        }
        // Button mapping: 0=Left(1), 1=Middle(2), 2=Right(3)
        const btn = e.button === 0 ? 1 : (e.button === 1 ? 2 : (e.button === 2 ? 3 : 1));
        sendInput({ type: 'mouse_button', button: btn, down: true });
    });

    window.addEventListener('mouseup', (e) => {
        const btn = e.button === 0 ? 1 : (e.button === 1 ? 2 : (e.button === 2 ? 3 : 1));
        sendInput({ type: 'mouse_button', button: btn, down: false });
    });

    // Mouse scroll wheel
    canvas.addEventListener('wheel', (e) => {
        e.preventDefault();
        const btn = e.deltaY < 0 ? 4 : 5; // 4 = Scroll Up, 5 = Scroll Down
        sendInput({ type: 'mouse_button', button: btn, down: true });
        setTimeout(() => sendInput({ type: 'mouse_button', button: btn, down: false }), 25);
    }, { passive: false });

    // Block browser context menu so right click works inside remote desktop
    canvas.addEventListener('contextmenu', (e) => e.preventDefault());

    // --- KEYBOARD HANDLING ---
    window.addEventListener('keydown', (e) => {
        // Let user type into paste modal normally
        if (pasteModal && !pasteModal.classList.contains('hidden')) return;

        // Hotkey: Ctrl+M toggles FPS Game Mode
        if (e.ctrlKey && e.code === 'KeyM') {
            e.preventDefault();
            toggleFpsMode();
            return;
        }

        // Prevent browser shortcuts (Tab, Backspace, Alt, F-keys) from hijacking remote desktop
        if (e.code === 'Tab' || e.code === 'Backspace' || e.code === 'AltLeft' || e.code === 'AltRight' || (e.code.startsWith('F') && e.code !== 'F11' && e.code !== 'F12')) {
            e.preventDefault();
        }

        const code = keyMap[e.code];
        if (code) {
            sendInput({ type: 'key', keycode: code, down: true });
        }
    });

    window.addEventListener('keyup', (e) => {
        if (pasteModal && !pasteModal.classList.contains('hidden')) return;
        const code = keyMap[e.code];
        if (code) {
            sendInput({ type: 'key', keycode: code, down: false });
        }
    });

    // --- FPS MODE TOGGLE ---
    function toggleFpsMode() {
        isFpsMode = !isFpsMode;
        if (isFpsMode) {
            btnMode.textContent = '🎯 FPS Mode';
            canvas.classList.add('fps-mode');
            canvas.requestPointerLock();
        } else {
            btnMode.textContent = '🖱️ Desktop';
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

    // --- FULLSCREEN TOGGLE ---
    btnFullscreen.addEventListener('click', () => {
        if (!document.fullscreenElement) {
            document.documentElement.requestFullscreen().catch(() => {});
        } else {
            document.exitFullscreen().catch(() => {});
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

    // Gamepad API loop
    function pollGamepad() {
        const gamepads = navigator.getGamepads ? navigator.getGamepads() : [];
        for (let i = 0; i < gamepads.length; i++) {
            if (gamepads[i] && gamepads[i].connected) {
                const axes = gamepads[i].axes.map(a => Math.abs(a) > 0.08 ? a : 0);
                const buttons = gamepads[i].buttons.map(b => b.pressed || b.value > 0.5);
                sendInput({ type: 'gamepad', axes, buttons });
                break;
            }
        }
        requestAnimationFrame(pollGamepad);
    }

    requestAnimationFrame(pollGamepad);
    connect();
})();
