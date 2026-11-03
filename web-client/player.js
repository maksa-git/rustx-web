(() => {
    const canvas = document.getElementById('screen-canvas');
    const ctx = canvas.getContext('2d', { alpha: false });
    const fpsBadge = document.getElementById('fps-badge');
    const resBadge = document.getElementById('res-badge');
    const modeText = document.getElementById('mode-text');
    const bar = document.getElementById('bar');

    let ws = null;
    let screenWidth = 1920;
    let screenHeight = 1080;
    let isPointerLocked = false;
    let virtualX = 960;
    let virtualY = 540;
    let isDesktopMode = true;

    let frameCount = 0;
    let lastFpsUpdate = performance.now();

    function toggleMode() {
        isDesktopMode = !isDesktopMode;
        if (modeText) {
            modeText.textContent = isDesktopMode ? 'Desktop Mode' : 'FPS Mode';
        }
    }

    function drawCursor(ctx, x, y) {
        ctx.save();
        ctx.shadowColor = 'rgba(0, 0, 0, 0.6)';
        ctx.shadowBlur = 4;
        ctx.fillStyle = '#ffffff';
        ctx.strokeStyle = '#000000';
        ctx.lineWidth = 1.5;

        ctx.beginPath();
        ctx.moveTo(x, y);
        ctx.lineTo(x, y + 17);
        ctx.lineTo(x + 4.5, y + 13);
        ctx.lineTo(x + 8.5, y + 19);
        ctx.lineTo(x + 11, y + 17.5);
        ctx.lineTo(x + 7, y + 12);
        ctx.lineTo(x + 13, y + 12);
        ctx.closePath();
        ctx.fill();
        ctx.stroke();
        ctx.restore();
    }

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

        ws = new WebSocket(wsUrl);
        ws.binaryType = 'blob';

        ws.onopen = () => {
            if (fpsBadge) fpsBadge.textContent = 'Connected';
        };

        ws.onclose = () => {
            if (fpsBadge) fpsBadge.textContent = 'Offline';
            setTimeout(connect, 1500);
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

                    if (isPointerLocked && isDesktopMode) {
                        drawCursor(ctx, virtualX, virtualY);
                    }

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

    function requestPointerLock() {
        canvas.requestPointerLock = canvas.requestPointerLock || canvas.mozRequestPointerLock;
        if (canvas.requestPointerLock) {
            canvas.requestPointerLock();
        }
    }

    document.addEventListener('pointerlockchange', () => {
        isPointerLocked = (document.pointerLockElement === canvas);
        if (bar) {
            if (isPointerLocked) bar.classList.add('autohide');
            else bar.classList.remove('autohide');
        }
    });

    canvas.addEventListener('click', () => {
        if (!isPointerLocked) requestPointerLock();
    });

    window.addEventListener('mousemove', (e) => {
        if (isPointerLocked) {
            virtualX += e.movementX;
            virtualY += e.movementY;
            virtualX = Math.max(0, Math.min(screenWidth, virtualX));
            virtualY = Math.max(0, Math.min(screenHeight, virtualY));

            sendInput({ type: 'mouse_move', x: virtualX, y: virtualY });
        } else {
            const rect = canvas.getBoundingClientRect();
            if (e.clientX >= rect.left && e.clientX <= rect.right &&
                e.clientY >= rect.top && e.clientY <= rect.bottom) {
                const scaleX = screenWidth / rect.width;
                const scaleY = screenHeight / rect.height;
                virtualX = Math.round((e.clientX - rect.left) * scaleX);
                virtualY = Math.round((e.clientY - rect.top) * scaleY);

                sendInput({ type: 'mouse_move', x: virtualX, y: virtualY });
            }
        }
    });

    window.addEventListener('mousedown', (e) => {
        if (!isPointerLocked && e.target === canvas) {
            requestPointerLock();
            return;
        }
        let btn = (e.button === 1) ? 2 : (e.button === 2 ? 3 : 1);
        sendInput({ type: 'mouse_button', button: btn, down: true });
    });

    window.addEventListener('mouseup', (e) => {
        let btn = (e.button === 1) ? 2 : (e.button === 2 ? 3 : 1);
        sendInput({ type: 'mouse_button', button: btn, down: false });
    });

    window.addEventListener('contextmenu', (e) => e.preventDefault());

    window.addEventListener('keydown', (e) => {
        if (e.ctrlKey && e.code === 'KeyM') {
            e.preventDefault();
            toggleMode();
            return;
        }
        if (isPointerLocked) e.preventDefault();
        const code = keyMap[e.code];
        if (code) sendInput({ type: 'key', keycode: code, down: true });
    });

    window.addEventListener('keyup', (e) => {
        if (isPointerLocked) e.preventDefault();
        const code = keyMap[e.code];
        if (code) sendInput({ type: 'key', keycode: code, down: false });
    });

    // Gamepad API Loop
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
