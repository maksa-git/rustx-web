(() => {
    const canvas = document.getElementById('screen-canvas');
    const ctx = canvas.getContext('2d', { alpha: false });
    const connBadge = document.getElementById('conn-badge');
    const resBadge = document.getElementById('resolution-badge');
    const fpsBadge = document.getElementById('fps-badge');
    const gamepadBadge = document.getElementById('gamepad-badge');
    const lockBtn = document.getElementById('lock-btn');
    const fullscreenBtn = document.getElementById('fullscreen-btn');
    const overlay = document.getElementById('overlay');
    const hud = document.getElementById('hud');

    let ws = null;
    let screenWidth = 1920;
    let screenHeight = 1080;
    let isPointerLocked = false;
    let virtualX = 960;
    let virtualY = 540;
    let isDesktopMode = true; // Default: show custom cursor when locked

    const modeBtn = document.getElementById('mode-btn');

    function toggleMode() {
        isDesktopMode = !isDesktopMode;
        if (isDesktopMode) {
            modeBtn.textContent = '🖱️ Mode: Desktop';
        } else {
            modeBtn.textContent = '🎯 Mode: FPS Game';
        }
    }

    if (modeBtn) {
        modeBtn.addEventListener('click', toggleMode);
    }

    function drawCursor(ctx, x, y) {
        ctx.save();
        ctx.shadowColor = 'rgba(0, 0, 0, 0.6)';
        ctx.shadowBlur = 4;
        ctx.shadowOffsetX = 1;
        ctx.shadowOffsetY = 1;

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

    // Performance metrics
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

        connBadge.textContent = 'Connecting...';
        connBadge.className = 'badge badge-disconnected';

        ws = new WebSocket(wsUrl);
        ws.binaryType = 'blob';

        ws.onopen = () => {
            connBadge.textContent = '● Connected';
            connBadge.className = 'badge badge-connected';
        };

        ws.onclose = () => {
            connBadge.textContent = 'Disconnected';
            connBadge.className = 'badge badge-disconnected';
            setTimeout(connect, 1500);
        };

        ws.onerror = (err) => {
            console.error('WebSocket Error:', err);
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
                        resBadge.textContent = `${screenWidth}x${screenHeight}`;
                        virtualX = Math.floor(screenWidth / 2);
                        virtualY = Math.floor(screenHeight / 2);
                    }
                } catch (e) {
                    console.error('Malformed JSON message:', e);
                }
            } else if (event.data instanceof Blob) {
                // High-speed image decoding via createImageBitmap
                try {
                    const bitmap = await createImageBitmap(event.data);
                    ctx.drawImage(bitmap, 0, 0, screenWidth, screenHeight);
                    bitmap.close();

                    // Render smooth visual hardware-style cursor when locked
                    if (isPointerLocked && isDesktopMode) {
                        drawCursor(ctx, virtualX, virtualY);
                    }

                    frameCount++;
                    const now = performance.now();
                    if (now - lastFpsUpdate >= 1000) {
                        const fps = Math.round((frameCount * 1000) / (now - lastFpsUpdate));
                        fpsBadge.textContent = `${fps} FPS`;
                        frameCount = 0;
                        lastFpsUpdate = now;
                    }
                } catch (e) {
                    // Bitmap decode error
                }
            }
        };
    }

    // Input Sender
    function sendInput(payload) {
        if (ws && ws.readyState === WebSocket.OPEN) {
            ws.send(JSON.stringify(payload));
        }
    }

    // Pointer Lock Management
    function requestPointerLock() {
        canvas.requestPointerLock = canvas.requestPointerLock || canvas.mozRequestPointerLock;
        if (canvas.requestPointerLock) {
            canvas.requestPointerLock();
        }
    }

    document.addEventListener('pointerlockchange', onPointerLockChange);
    document.addEventListener('mozpointerlockchange', onPointerLockChange);

    function onPointerLockChange() {
        if (document.pointerLockElement === canvas || document.mozPointerLockElement === canvas) {
            isPointerLocked = true;
            overlay.classList.add('hidden');
            lockBtn.textContent = '🔓 Unlock Mouse';
            hud.classList.add('autohide');
        } else {
            isPointerLocked = false;
            overlay.classList.remove('hidden');
            lockBtn.textContent = '🔒 Lock Mouse';
            hud.classList.remove('autohide');
        }
    }

    lockBtn.addEventListener('click', () => {
        if (isPointerLocked) {
            document.exitPointerLock();
        } else {
            requestPointerLock();
        }
    });

    overlay.addEventListener('click', requestPointerLock);
    canvas.addEventListener('click', () => {
        if (!isPointerLocked) requestPointerLock();
    });

    fullscreenBtn.addEventListener('click', () => {
        if (!document.fullscreenElement) {
            document.documentElement.requestFullscreen();
        } else {
            document.exitFullscreen();
        }
    });

    // Mouse Movement Handling
    window.addEventListener('mousemove', (e) => {
        if (isPointerLocked) {
            // In pointer lock: accumulate relative motion and clamp to screen bounds
            virtualX += e.movementX;
            virtualY += e.movementY;
            virtualX = Math.max(0, Math.min(screenWidth, virtualX));
            virtualY = Math.max(0, Math.min(screenHeight, virtualY));

            sendInput({
                type: 'mouse_move',
                x: virtualX,
                y: virtualY
            });
        } else {
            // Absolute coordinates based on canvas display box
            const rect = canvas.getBoundingClientRect();
            if (e.clientX >= rect.left && e.clientX <= rect.right &&
                e.clientY >= rect.top && e.clientY <= rect.bottom) {
                const scaleX = screenWidth / rect.width;
                const scaleY = screenHeight / rect.height;
                virtualX = Math.round((e.clientX - rect.left) * scaleX);
                virtualY = Math.round((e.clientY - rect.top) * scaleY);

                sendInput({
                    type: 'mouse_move',
                    x: virtualX,
                    y: virtualY
                });
            }
        }
    });

    // Mouse Buttons
    window.addEventListener('mousedown', (e) => {
        if (!isPointerLocked && e.target === canvas) {
            requestPointerLock();
            return;
        }
        let btn = 1; // Left
        if (e.button === 1) btn = 2; // Middle
        if (e.button === 2) btn = 3; // Right

        sendInput({
            type: 'mouse_button',
            button: btn,
            down: true
        });
    });

    window.addEventListener('mouseup', (e) => {
        let btn = 1;
        if (e.button === 1) btn = 2;
        if (e.button === 2) btn = 3;

        sendInput({
            type: 'mouse_button',
            button: btn,
            down: false
        });
    });

    // Prevent context menu
    window.addEventListener('contextmenu', (e) => e.preventDefault());

    // Keyboard Events
    window.addEventListener('keydown', (e) => {
        if (e.ctrlKey && e.code === 'KeyM') {
            e.preventDefault();
            toggleMode();
            return;
        }
        if (isPointerLocked) {
            e.preventDefault();
        }
        const keycode = keyMap[e.code];
        if (keycode) {
            sendInput({
                type: 'key',
                keycode: keycode,
                down: true
            });
        }
    });

    window.addEventListener('keyup', (e) => {
        if (isPointerLocked) {
            e.preventDefault();
        }
        const keycode = keyMap[e.code];
        if (keycode) {
            sendInput({
                type: 'key',
                keycode: keycode,
                down: false
            });
        }
    });

    // Gamepad API Poll Loop
    function pollGamepad() {
        const gamepads = navigator.getGamepads ? navigator.getGamepads() : [];
        let activePad = null;

        for (let i = 0; i < gamepads.length; i++) {
            if (gamepads[i] && gamepads[i].connected) {
                activePad = gamepads[i];
                break;
            }
        }

        if (activePad) {
            gamepadBadge.classList.remove('hidden');

            const axes = activePad.axes.map(a => Math.abs(a) > 0.08 ? a : 0); // 8% deadzone
            const buttons = activePad.buttons.map(b => b.pressed || b.value > 0.5);

            sendInput({
                type: 'gamepad',
                axes: axes,
                buttons: buttons
            });
        } else {
            gamepadBadge.classList.add('hidden');
        }

        requestAnimationFrame(pollGamepad);
    }

    requestAnimationFrame(pollGamepad);
    connect();
})();
