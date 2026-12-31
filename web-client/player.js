(() => {
    const $ = (id) => document.getElementById(id);
    const on = (el, ev, fn, opts) => el && el.addEventListener(ev, fn, opts);
    const setLabel = (btn, text) => {
        if (!btn) return;
        const lbl = btn.querySelector('.btn-label');
        if (lbl) lbl.textContent = text;
        else btn.textContent = text;
    };
    const isHidden = (el) => !el || el.classList.contains('hidden');
    const browserSettings = $('browser-settings');
    const root = document.documentElement;
    const springs = window.RustXSprings;
    springs?.bindPress?.(document);
    const uiVersion = document.querySelector('meta[name="rustx-ui-version"]').content;
    for (const [id, key, attribute, checkedValue, defaultChecked] of [
        ['transparency-switch', 'rustx-transparency', 'data-reduced-transparency', null, true],
        ['theme-switch', 'rustx-light-theme', 'data-theme', 'light', false],
    ]) {
        const control = $(id);
        let saved;
        try { saved = localStorage.getItem(key); } catch {}
        control.checked = saved == null ? defaultChecked : saved === 'true';
        const apply = () => {
            const value = control.checked ? checkedValue : defaultChecked ? 'true' : null;
            if (value === null) root.removeAttribute(attribute);
            else root.setAttribute(attribute, value);
        };
        apply();
        on(control, 'change', () => {
            apply();
            try { localStorage.setItem(key, String(control.checked)); } catch {}
        });
    }
    const cancelExit = (el) => {
        if (!el) return;
        if (springs?.cancelExit) springs.cancelExit(el);
        else {
            delete el.dataset.closing;
            el.classList.remove('is-exiting');
        }
    };
    const closeSettingsDialog = () => {
        if (!browserSettings.open || browserSettings.dataset.closing === 'true') return;
        springs?.animateExit(browserSettings, () => browserSettings.close(), { duration: 85 });
    };
    on($('btn-settings'), 'click', () => {
        cancelExit(browserSettings);
        browserSettings.showModal();
    });
    on(browserSettings, 'cancel', (e) => {
        e.preventDefault();
        closeSettingsDialog();
    });
    on($('btn-settings-done'), 'click', (e) => {
        e.preventDefault();
        closeSettingsDialog();
    });

    function parseHexRgb(hex) {
        if (typeof hex !== 'string') return null;
        const clean = hex.trim().replace(/^#/, '');
        if (!/^[0-9a-fA-F]{6}$/.test(clean)) return null;
        return [
            parseInt(clean.slice(0, 2), 16),
            parseInt(clean.slice(2, 4), 16),
            parseInt(clean.slice(4, 6), 16),
        ];
    }

    function rgbToHsl(rgb) {
        const r = rgb[0] / 255.0;
        const g = rgb[1] / 255.0;
        const b = rgb[2] / 255.0;
        const max = Math.max(r, g, b);
        const min = Math.min(r, g, b);
        const l = (max + min) * 0.5;
        if (Math.abs(max - min) < 1e-5) return [0, 0, l];
        const d = max - min;
        const s = l > 0.5 ? d / (2.0 - max - min) : d / (max + min);
        let h;
        if (Math.abs(max - r) < 1e-5) h = (g - b) / d + (g < b ? 6 : 0);
        else if (Math.abs(max - g) < 1e-5) h = (b - r) / d + 2;
        else h = (r - g) / d + 4;
        return [((h * 60) % 360 + 360) % 360, s, l];
    }

    function rgbHex(rgb) {
        return '#' + rgb.map((v) => v.toString(16).padStart(2, '0')).join('');
    }

    const GNOME_ACCENTS = [
        ['blue', '#4f80e8'],
        ['teal', '#2190a4'],
        ['green', '#2f9e5b'],
        ['yellow', '#b45309'],
        ['orange', '#c9581a'],
        ['red', '#c0392b'],
        ['pink', '#be4d85'],
        ['purple', '#8449a8'],
        ['slate', '#64748b'],
    ];
    const ACCENT_BY_HEX = Object.fromEntries(GNOME_ACCENTS.map(([name, hex]) => [hex, name]));
    ACCENT_BY_HEX['#3584e4'] = 'blue';
    ACCENT_BY_HEX['#7ba3ff'] = 'blue';
    const ACCENT_HUES = GNOME_ACCENTS
        .filter(([name]) => name !== 'slate')
        .map(([name, hex]) => [name, rgbToHsl(parseHexRgb(hex))[0]]);

    function applyAdwaitaTheme(seedHex) {
        const rgb = parseHexRgb(seedHex);
        if (!rgb) return;
        const hex = rgbHex(rgb);
        let accent = ACCENT_BY_HEX[hex];
        if (!accent) {
            const [h, s] = rgbToHsl(rgb);
            if (s < 0.14) {
                accent = 'slate';
            } else {
                accent = 'blue';
                let best = Infinity;
                for (const [name, ah] of ACCENT_HUES) {
                    const diff = Math.abs(h - ah);
                    const dist = Math.min(diff, 360 - diff);
                    if (dist < best) {
                        best = dist;
                        accent = name;
                    }
                }
            }
        }
        if (accent === 'blue') root.removeAttribute('data-accent');
        else root.setAttribute('data-accent', accent);
    }

    let canvas = $('screen-canvas');
    const viewport = $('viewport');
    const controlBar = $('control-bar');
    const btnToggleMenu = $('btn-toggle-menu');
    const statusDot = $('status-dot');
    const fpsBadge = $('fps-badge');
    const resBadge = $('res-badge');
    const btnAudio = $('btn-audio');
    const audioVol = $('audio-vol');
    const audioSlider = $('audio-slider');
    const btnFiles = $('btn-files');
    const btnPaste = $('btn-paste');
    const btnMode = $('btn-mode');
    const btnFullscreen = $('btn-fullscreen');
    const btnLogout = $('btn-logout');

    const filesDrawer = $('files-drawer');
    const filesPathEl = $('files-path');
    const filesListEl = $('files-list');
    const filesProgress = $('files-progress');
    const setFilesProgress = (percent) => {
        const clamped = Math.max(0, Math.min(100, percent));
        filesProgress.style.setProperty('--progress-scale', String(clamped / 100));
        filesProgress.setAttribute('aria-valuenow', String(clamped));
    };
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
    let locking = false;
    let latestRemoteClip = '';
    let currentFilesDir = 'Downloads';
    let autoFitEnabled = true; // always on
    let didInitialAutoFit = false;
    let resizeDebounce = null;
    const STREAM_PRESET = 'crisp'; // always on

    let filterEnabled = true;
    let renderer = null;
    const pendingBatches = [];
    let minValidFrameId = 0;
    let highestAckSent = 0;
    let hasAckSent = false;
    let reconnectAttempts = 0;
    let reconnectTimer = null;
    let lastCursorCss = '';
    let rafScheduled = false;
    let frameCount = 0;
    let lastFpsUpdate = performance.now();
    let targetStreamFps = 60;
    let streamIdle = false;
    let lastPresentTs = 0;
    let stallGapStreak = 0;
    let lowFpsStreak = 0;
    let healthyFpsStreak = 0;
    let recentMotionCount = 0;
    let motionWindowStart = performance.now();
    const dropTimestamps = [];
    let adaptiveConstrained = false;

    function recordFrameDrop(nowTs = performance.now()) {
        dropTimestamps.push(nowTs);
        const cutoff = nowTs - 1500;
        while (dropTimestamps.length && dropTimestamps[0] < cutoff) dropTimestamps.shift();
        evaluateAdaptiveMotion(nowTs);
    }

    function evaluateAdaptiveMotion(nowTs = performance.now()) {
        const cutoff = nowTs - 1500;
        while (dropTimestamps.length && dropTimestamps[0] < cutoff) dropTimestamps.shift();
        const heavyDrops = dropTimestamps.length >= 2;
        const heavyMotion = nowTs - motionWindowStart <= 1000 && recentMotionCount >= 18;
        const shouldConstrain = !streamIdle && (heavyDrops || lowFpsStreak >= 1 || stallGapStreak >= 2 || (heavyMotion && lowFpsStreak > 0));
        const canRecover = streamIdle || (!heavyDrops && stallGapStreak === 0 && healthyFpsStreak >= 2);

        if (!adaptiveConstrained && shouldConstrain) {
            adaptiveConstrained = true;
            springs?.setMotionMode?.('low-fps');
            fpsBadge?.classList.add('low-fps');
        } else if (adaptiveConstrained && canRecover) {
            adaptiveConstrained = false;
            springs?.setMotionMode?.('normal');
            fpsBadge?.classList.remove('low-fps');
        }
    }

    function resetAdaptiveMotion() {
        streamIdle = false;
        lastPresentTs = 0;
        stallGapStreak = 0;
        lowFpsStreak = 0;
        healthyFpsStreak = 0;
        recentMotionCount = 0;
        motionWindowStart = performance.now();
        dropTimestamps.length = 0;
        adaptiveConstrained = false;
        springs?.setMotionMode?.('normal');
        fpsBadge?.classList.remove('low-fps');
    }

    let pendingMouseX = null;
    let pendingMouseY = null;
    let lastMouseSentAt = 0;
    let trailingMouseTimer = null;
    let toastTimer = null;

    let cachedRect = { left: 0, top: 0, width: 1, height: 1 };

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

    // --- WEBGL1 CELERON-SAFE DEBAND / DEBLOCK / IGN-DITHER RENDERER (+ 2D FALLBACK) ---
    const VS_SRC = `
        attribute vec2 a_pos;
        varying vec2 v_uv;
        void main() {
            v_uv = vec2(a_pos.x * 0.5 + 0.5, 0.5 - a_pos.y * 0.5);
            gl_Position = vec4(a_pos, 0.0, 1.0);
        }
    `;

    const FS_SRC = `
        #ifdef GL_FRAGMENT_PRECISION_HIGH
        precision highp float;
        #else
        precision mediump float;
        #endif
        uniform sampler2D u_tex;
        uniform vec2 u_res;
        uniform vec2 u_texel;
        uniform float u_filter;
        varying vec2 v_uv;

        float luma(vec3 c) {
            return dot(c, vec3(0.299, 0.587, 0.114));
        }

        void main() {
            vec4 center = texture2D(u_tex, v_uv);
            if (u_filter < 0.5) {
                gl_FragColor = center;
                return;
            }
            vec3 c0 = center.rgb;
            vec2 o1 = vec2(2.0, 1.0) * u_texel;
            vec2 o2 = vec2(-1.0, 2.0) * u_texel;
            vec3 s1 = texture2D(u_tex, v_uv + o1).rgb;
            vec3 s2 = texture2D(u_tex, v_uv - o1).rgb;
            vec3 s3 = texture2D(u_tex, v_uv + o2).rgb;
            vec3 s4 = texture2D(u_tex, v_uv - o2).rgb;

            vec3 maxDiff = max(max(abs(s1 - c0), abs(s2 - c0)), max(abs(s3 - c0), abs(s4 - c0)));
            float diffPeak = max(maxDiff.r, max(maxDiff.g, maxDiff.b));
            float flatMask = 1.0 - smoothstep(0.011, 0.022, diffPeak);

            vec2 px = v_uv * u_res;
            vec2 b8 = mod(px, 8.0);
            float nearSeam = step(b8.x, 1.1) + step(6.9, b8.x) + step(b8.y, 1.1) + step(6.9, b8.y);
            float blendW = flatMask * (0.42 + 0.18 * clamp(nearSeam, 0.0, 1.0));

            vec3 avg = (s1 + s2 + s3 + s4) * 0.25;
            vec3 col = mix(c0, avg, blendW);

            float ign = fract(52.9829189 * fract(dot(floor(px), vec2(0.06711056, 0.00583715))));
            float dither = (ign - 0.5) * (1.2 / 255.0) * flatMask * (1.0 - smoothstep(0.4, 0.9, luma(col)));
            gl_FragColor = vec4(clamp(col + dither, 0.0, 1.0), 1.0);
        }
    `;

    function compileShader(gl, type, src) {
        const sh = gl.createShader(type);
        gl.shaderSource(sh, src);
        gl.compileShader(sh);
        if (!gl.getShaderParameter(sh, gl.COMPILE_STATUS)) {
            gl.deleteShader(sh);
            return null;
        }
        return sh;
    }

    function createFreshCanvas() {
        const fresh = document.createElement('canvas');
        fresh.id = 'screen-canvas';
        fresh.tabIndex = 0;
        if (isFpsMode) fresh.classList.add('fps-mode');
        canvas.replaceWith(fresh);
        canvas = fresh;
        return fresh;
    }

    function initRenderer() {
        const glOpts = {
            alpha: false,
            antialias: false,
            depth: false,
            stencil: false,
            preserveDrawingBuffer: true,
            powerPreference: 'low-power',
        };
        const gl = canvas.getContext('webgl', glOpts);
        if (gl) {
            let isSoftware = false;
            try {
                const dbg = gl.getExtension('WEBGL_debug_renderer_info');
                if (dbg) {
                    const rStr = String(gl.getParameter(dbg.UNMASKED_RENDERER_WEBGL) || '');
                    if (/swiftshader|llvmpipe|softpipe|microsoft basic render|vmware/i.test(rStr)) {
                        isSoftware = true;
                    }
                }
            } catch {}

            if (!isSoftware) {
                const vs = compileShader(gl, gl.VERTEX_SHADER, VS_SRC);
                const fs = compileShader(gl, gl.FRAGMENT_SHADER, FS_SRC);
                const prog = vs && fs ? gl.createProgram() : null;
                if (prog) {
                    gl.attachShader(prog, vs);
                    gl.attachShader(prog, fs);
                    gl.linkProgram(prog);
                    if (gl.getProgramParameter(prog, gl.LINK_STATUS)) {
                        gl.useProgram(prog);
                        const vbo = gl.createBuffer();
                        gl.bindBuffer(gl.ARRAY_BUFFER, vbo);
                        gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 1, -1, -1, 1, 1, 1]), gl.STATIC_DRAW);
                        const aPos = gl.getAttribLocation(prog, 'a_pos');
                        gl.enableVertexAttribArray(aPos);
                        gl.vertexAttribPointer(aPos, 2, gl.FLOAT, false, 0, 0);

                        const tex = gl.createTexture();
                        gl.bindTexture(gl.TEXTURE_2D, tex);
                        gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
                        gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
                        gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
                        gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
                        gl.pixelStorei(gl.UNPACK_ALIGNMENT, 1);

                        const uTex = gl.getUniformLocation(prog, 'u_tex');
                        const uRes = gl.getUniformLocation(prog, 'u_res');
                        const uTexel = gl.getUniformLocation(prog, 'u_texel');
                        const uFilter = gl.getUniformLocation(prog, 'u_filter');
                        gl.uniform1i(uTex, 0);

                        renderer = {
                            mode: 'webgl',
                            gl,
                            tex,
                            uRes,
                            uTexel,
                            uFilter,
                            texW: 0,
                            texH: 0,
                        };
                        return;
                    }
                }
            }
            // Release WebGL context before falling back to 2D Canvas
            createFreshCanvas();
        }

        const ctx2d = canvas.getContext('2d', { alpha: false });
        if (ctx2d) ctx2d.imageSmoothingEnabled = false;
        renderer = { mode: '2d', ctx: ctx2d };
        filterEnabled = false;
    }

    function updateGlTexFilter() {
        if (!renderer || renderer.mode !== 'webgl' || renderer.texW === 0) return;
        const { gl } = renderer;
        const dpr = window.devicePixelRatio || 1;
        const isOneToOne = Math.abs(screenWidth - cachedRect.width * dpr) < 2 && Math.abs(screenHeight - cachedRect.height * dpr) < 2;
        const mode = isOneToOne ? gl.NEAREST : gl.LINEAR;
        gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, mode);
        gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, mode);
    }

    function resizeRenderer(w, h) {
        if (renderer?.mode === 'webgl' && renderer.texW === w && renderer.texH === h) return;
        if (renderer?.mode === '2d' && canvas.width === w && canvas.height === h) return;
        canvas.width = w;
        canvas.height = h;
        if (!renderer) return;
        if (renderer.mode === 'webgl') {
            const { gl, tex, uRes, uTexel } = renderer;
            gl.viewport(0, 0, w, h);
            gl.bindTexture(gl.TEXTURE_2D, tex);
            gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, w, h, 0, gl.RGBA, gl.UNSIGNED_BYTE, null);
            renderer.texW = w;
            renderer.texH = h;
            gl.uniform2f(uRes, w, h);
            gl.uniform2f(uTexel, 1 / w, 1 / h);
        } else if (renderer.ctx) {
            renderer.ctx.imageSmoothingEnabled = false;
        }
        requestAnimationFrame(refreshCanvasRect);
    }

    function presentWebGL() {
        if (!renderer || renderer.mode !== 'webgl' || renderer.texW === 0) return;
        const { gl, uFilter } = renderer;
        gl.uniform1f(uFilter, filterEnabled ? 1.0 : 0.0);
        gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
    }

    initRenderer();
    resizeRenderer(screenWidth, screenHeight);

    function refreshCanvasRect() {
        const r = canvas.getBoundingClientRect();
        if (r.width > 0 && r.height > 0) {
            // object-fit can letterbox the stream inside the canvas element.
            const scale = Math.min(r.width / screenWidth, r.height / screenHeight);
            const width = screenWidth * scale;
            const height = screenHeight * scale;
            const left = r.left + (r.width - width) / 2;
            const top = r.top + (r.height - height) / 2;
            cachedRect = { left, top, width, height, right: left + width, bottom: top + height };
        }
        updateGlTexFilter();
    }
    if (window.ResizeObserver) {
        new ResizeObserver(refreshCanvasRect).observe(viewport);
    }
    on(window, 'resize', refreshCanvasRect);
    on(window, 'scroll', refreshCanvasRect);

    const wsUrl = (path) => `${location.protocol === 'https:' ? 'wss:' : 'ws:'}//${location.host}${path}`;
    const isModalOpen = () => browserSettings.open || !isHidden(pasteModal) || !isHidden(loginModal);

    function showToast(msg, ms = 3200) {
        if (!portalToast) return;
        cancelExit(portalToast);
        portalToast.textContent = msg;
        portalToast.classList.remove('hidden');
        clearTimeout(toastTimer);
        toastTimer = setTimeout(() => {
            springs?.animateExit(
                portalToast,
                () => portalToast.classList.add('hidden'),
                { duration: 80, transform: 'translate3d(-50%, 6px, 0) scale(0.97)' }
            );
        }, ms);
    }

    function showOverlay(msg) {
        if (!overlay) return;
        overlay.classList.remove('hidden');
        if (overlayMsg) overlayMsg.textContent = msg;
    }

    const hideOverlay = () => overlay?.classList.add('hidden');

    function connect() {
        if (locking || ws?.readyState === WebSocket.OPEN || ws?.readyState === WebSocket.CONNECTING) return;
        clearTimeout(reconnectTimer);
        reconnectTimer = null;
        showOverlay('Connecting to remote desktop...');
        const socket = ws = new WebSocket(wsUrl('/ws'));
        ws.binaryType = 'arraybuffer';

        ws.onopen = () => {
            reconnectAttempts = 0;
            fetch('/ui-version', { cache: 'no-store' })
                .then((response) => response.ok ? response.text() : '')
                .then((version) => {
                    if (/^[0-9a-f]{16}$/.test(version) && version !== uiVersion) location.reload();
                })
                .catch(() => {});
            hideOverlay();
            pendingBatches.splice(0).forEach(discardBatch);
            minValidFrameId = 0;
            highestAckSent = 0;
            hasAckSent = false;
            lastCursorCss = '';
            didInitialAutoFit = false;
            frameCount = 0;
            lastFpsUpdate = performance.now();
            resetAdaptiveMotion();
            statusDot?.classList.add('live');
            if (fpsBadge) fpsBadge.textContent = 'Connected';
            refreshCanvasRect();
        };

        ws.onclose = async () => {
            if (socket !== ws || locking) return;
            stopAudio();
            resetAdaptiveMotion();
            statusDot?.classList.remove('live');
            if (fpsBadge) fpsBadge.textContent = 'Offline';
            // A password may have been enabled while this tab was connected.
            try {
                const st = await fetch('/api/auth/status', { cache: 'no-store', signal: AbortSignal.timeout(5000) }).then((r) => r.json());
                if (socket !== ws || locking) return;
                btnLogout?.classList.toggle('hidden', !st.enabled);
                if (st.enabled && !st.authenticated) {
                    location.reload();
                    return;
                }
            } catch {}
            reconnectAttempts++;
            const baseDelay = Math.min(30000, 1000 * Math.pow(2, Math.min(reconnectAttempts - 1, 5)));
            const delayMs = Math.round(baseDelay * (0.8 + Math.random() * 0.4));
            showOverlay(`Disconnected. Reconnecting in ${(delayMs / 1000).toFixed(1)}s...`);
            clearTimeout(reconnectTimer);
            reconnectTimer = setTimeout(connect, delayMs);
        };

        ws.onerror = () => socket.close();

        ws.onmessage = ({ data }) => {
            if (typeof data === 'string') {
                handleServerText(data);
            } else if (data instanceof ArrayBuffer && data.byteLength >= 8) {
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
            if (Number.isFinite(msg.fps) && msg.fps > 0) targetStreamFps = Math.min(120, msg.fps);
            resizeRenderer(screenWidth, screenHeight);
            if (resBadge) resBadge.textContent = `${screenWidth}x${screenHeight}`;
            virtualX = Math.floor(screenWidth / 2);
            virtualY = Math.floor(screenHeight / 2);
            // Defaults applied immediately on connect: Crisp mode + Auto-Fit (Smart filter is on by default).
            if (msg.preset !== STREAM_PRESET) sendInput({ type: 'set_quality', preset: STREAM_PRESET });
            if (!didInitialAutoFit) {
                didInitialAutoFit = true;
                triggerAutoFitResize();
            }
            if (msg.auth_enabled) btnLogout?.classList.remove('hidden');
            if (typeof msg.theme_seed === 'string') applyAdwaitaTheme(msg.theme_seed);
        } else if (msg.type === 'theme' && typeof msg.seed === 'string') {
            applyAdwaitaTheme(msg.seed);
        } else if (msg.type === 'cursor' && !isFpsMode && msg.cursor) {
            if (msg.cursor !== lastCursorCss) {
                lastCursorCss = msg.cursor;
                canvas.style.cursor = msg.cursor;
            }
        } else if (msg.type === 'idle') {
            streamIdle = true;
            lowFpsStreak = 0;
            stallGapStreak = 0;
            healthyFpsStreak = 2;
            evaluateAdaptiveMotion(performance.now());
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

    const ackBuf = new Uint8Array(5);
    function sendFrameAck(frameId) {
        if (ws?.readyState !== WebSocket.OPEN) return;
        ackBuf[0] = 5;
        ackBuf[1] = (frameId >>> 24) & 0xff;
        ackBuf[2] = (frameId >>> 16) & 0xff;
        ackBuf[3] = (frameId >>> 8) & 0xff;
        ackBuf[4] = frameId & 0xff;
        ws.send(ackBuf);
    }

    // Wraparound-safe u32 sequence comparison: true when `a` is strictly older than `b`.
    const seqBefore = (a, b) => ((a - b) | 0) < 0;
    const MAX_PENDING_BATCHES = 8;
    const STALE_BATCH_MS = 120;

    function sendMonotonicAck(frameId) {
        if (!hasAckSent || seqBefore(highestAckSent, frameId)) {
            hasAckSent = true;
            highestAckSent = frameId;
            sendFrameAck(frameId);
        }
    }

    function discardBatch(batch) {
        batch.discarded = true;
        for (const r of batch.rects) r.bitmap?.close();
        batch.rects.length = 0;
    }

    function evictStalePendingBatches(nowTs = performance.now()) {
        while (pendingBatches.length > 4 && !pendingBatches[0].ready && nowTs - pendingBatches[0].createdAt > STALE_BATCH_MS) {
            discardBatch(pendingBatches.shift());
            recordFrameDrop(nowTs);
        }
        while (pendingBatches.length > MAX_PENDING_BATCHES) {
            discardBatch(pendingBatches.shift());
            recordFrameDrop(nowTs);
        }
    }

    on(document, 'visibilitychange', () => {
        if (document.hidden) {
            pendingBatches.splice(0).forEach(discardBatch);
            lastPresentTs = 0;
            stallGapStreak = 0;
        } else {
            lastFpsUpdate = performance.now();
            frameCount = 0;
            evictStalePendingBatches();
            if (pendingBatches.length > 0 && pendingBatches[0].ready) schedulePresent();
        }
    });

    function enqueueFrame(buf) {
        const nowTs = performance.now();
        evictStalePendingBatches(nowTs);
        if (document.hidden) {
            // Background tabs pause rAF; keep at most the newest batch to prevent OOM.
            pendingBatches.splice(0).forEach(discardBatch);
        }

        const dv = new DataView(buf);
        const isV2 = dv.getUint8(0) === 0xff && dv.getUint8(1) === 0xfe;

        if (!isV2) {
            const x = dv.getUint16(0, false);
            const y = dv.getUint16(2, false);
            const w = dv.getUint16(4, false);
            const h = dv.getUint16(6, false);
            const batch = { id: 0, v2: false, ready: false, discarded: false, createdAt: nowTs, rects: [] };
            pendingBatches.push(batch);
            const blob = new Blob([new Uint8Array(buf, 8)], { type: 'image/jpeg' });
            createImageBitmap(blob).then(
                (bitmap) => {
                    if (batch.discarded) {
                        bitmap.close();
                        return;
                    }
                    batch.rects = [{ x, y, w, h, bitmap }];
                    batch.ready = true;
                    schedulePresent();
                },
                () => {
                    batch.ready = true;
                    schedulePresent();
                },
            );
            return;
        }

        const frameId = dv.getUint32(2, false);
        const flags = dv.getUint8(6);
        const count = dv.getUint8(7);
        const isKf = (flags & 1) !== 0;
        const isMotion = (flags & 2) !== 0;
        if (isMotion) {
            if (nowTs - motionWindowStart > 1000) {
                motionWindowStart = nowTs;
                recentMotionCount = 0;
            }
            recentMotionCount++;
        }
        if (isKf) {
            minValidFrameId = frameId;
            if (hasAckSent && seqBefore(frameId, highestAckSent)) {
                hasAckSent = false;
                highestAckSent = 0;
            }
            for (let i = pendingBatches.length - 1; i >= 0; i--) {
                const old = pendingBatches[i];
                if (old.v2 && seqBefore(old.id, frameId)) {
                    discardBatch(old);
                    pendingBatches.splice(i, 1);
                }
            }
        }

        const slices = [];
        let off = 8;
        for (let i = 0; i < count; i++) {
            if (off + 13 > buf.byteLength) break;
            const x = dv.getUint16(off, false);
            const y = dv.getUint16(off + 2, false);
            const w = dv.getUint16(off + 4, false);
            const h = dv.getUint16(off + 6, false);
            const codec = dv.getUint8(off + 8);
            const len = dv.getUint32(off + 9, false);
            off += 13;
            if (off + len > buf.byteLength) break;
            const mime = codec === 2 ? 'image/png' : 'image/jpeg';
            slices.push({ x, y, w, h, blob: new Blob([new Uint8Array(buf, off, len)], { type: mime }) });
            off += len;
        }

        const batch = { id: frameId, v2: true, ready: false, discarded: false, createdAt: nowTs, rects: [] };
        pendingBatches.push(batch);

        Promise.all(
            slices.map((s) =>
                createImageBitmap(s.blob).then((bitmap) => ({ x: s.x, y: s.y, w: s.w, h: s.h, bitmap })),
            ),
        ).then(
            (decoded) => {
                if (batch.discarded) {
                    for (const r of decoded) r.bitmap.close();
                    return;
                }
                batch.rects = decoded;
                batch.ready = true;
                sendMonotonicAck(frameId);
                schedulePresent();
            },
            () => {
                if (batch.discarded) return;
                batch.ready = true;
                sendMonotonicAck(frameId);
                schedulePresent();
            },
        );
    }

    function schedulePresent() {
        if (!rafScheduled) {
            rafScheduled = true;
            requestAnimationFrame(presentReadyFrames);
        }
    }

    function presentReadyFrames() {
        rafScheduled = false;
        let drewAny = false;
        const nowTs = performance.now();

        evictStalePendingBatches(nowTs);

        if (renderer?.mode === 'webgl') {
            renderer.gl.bindTexture(renderer.gl.TEXTURE_2D, renderer.tex);
        }

        while (pendingBatches.length > 0 && pendingBatches[0].ready) {
            const batch = pendingBatches.shift();
            const stale = batch.v2 && seqBefore(batch.id, minValidFrameId);

            if (!stale && batch.rects.length > 0) {
                for (const r of batch.rects) {
                    if (renderer?.mode === 'webgl') {
                        if (r.x + r.w <= renderer.texW && r.y + r.h <= renderer.texH) {
                            renderer.gl.texSubImage2D(
                                renderer.gl.TEXTURE_2D,
                                0,
                                r.x,
                                r.y,
                                renderer.gl.RGBA,
                                renderer.gl.UNSIGNED_BYTE,
                                r.bitmap,
                            );
                        }
                    } else if (renderer?.ctx) {
                        renderer.ctx.drawImage(r.bitmap, r.x, r.y, r.w, r.h);
                    }
                    r.bitmap.close();
                }
                drewAny = true;
                frameCount++;
            } else {
                for (const r of batch.rects) r.bitmap.close();
            }
        }

        if (drewAny) {
            if (renderer?.mode === 'webgl') presentWebGL();
            const now = performance.now();
            if (streamIdle) {
                streamIdle = false;
                lastPresentTs = now;
            } else if (lastPresentTs > 0) {
                const gapMs = now - lastPresentTs;
                if (gapMs > 90 && gapMs < 1500) stallGapStreak = Math.min(4, stallGapStreak + 1);
                else if (gapMs <= 50) stallGapStreak = Math.max(0, stallGapStreak - 1);
                lastPresentTs = now;
            } else {
                lastPresentTs = now;
            }
            const elapsed = now - lastFpsUpdate;
            if (elapsed > 5000) {
                frameCount = 0;
                lastFpsUpdate = now;
            } else if (elapsed >= 1000) {
                const fps = Math.round((frameCount * 1000) / elapsed);
                const lowThreshold = Math.max(12, Math.min(22, Math.round(targetStreamFps * 0.45)));
                const recoverThreshold = Math.max(18, Math.min(28, Math.round(targetStreamFps * 0.6)));
                if (fps < lowThreshold && frameCount >= 2) {
                    lowFpsStreak = Math.min(4, lowFpsStreak + 1);
                    healthyFpsStreak = 0;
                } else if (fps >= recoverThreshold) {
                    healthyFpsStreak = Math.min(4, healthyFpsStreak + 1);
                    lowFpsStreak = 0;
                }
                evaluateAdaptiveMotion(now);
                if (fpsBadge) fpsBadge.textContent = `${fps} FPS`;
                frameCount = 0;
                lastFpsUpdate = now;
            }
        }

        if (pendingBatches.length > 0 && pendingBatches[0].ready) {
            schedulePresent();
        }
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
            gainNode.gain.value = audioVol.valueAsNumber / 100;
            gainNode.connect(audioCtx.destination);
        }
        if (audioCtx.state === 'suspended') audioCtx.resume().catch(() => {});
        nextPlayTime = audioCtx.currentTime + 0.05;

        audioWs = new WebSocket(wsUrl('/ws/audio'));
        audioWs.binaryType = 'arraybuffer';
        audioWs.onclose = (event) => {
            if (event.target === audioWs) stopAudio();
        };
        audioWs.onmessage = ({ data }) => {
            const ctx = audioCtx;
            const gain = gainNode;
            if (!(data instanceof ArrayBuffer) || data.byteLength <= 12 || !ctx || !gain || ctx.state === 'closed') return;
            const dv = new DataView(data);
            if (dv.getUint8(0) !== 0xA1) return;
            const rate = dv.getUint16(1, false);
            if (!Number.isFinite(rate) || rate < 8000 || rate > 192000) return;
            const lState = { pred: dv.getInt16(4, true), index: Math.min(88, dv.getUint8(6)) };
            const rState = { pred: dv.getInt16(8, true), index: Math.min(88, dv.getUint8(10)) };
            const nRest = data.byteLength - 12;
            const buf = ctx.createBuffer(2, 1 + nRest, rate);
            const chL = buf.getChannelData(0);
            const chR = buf.getChannelData(1);
            chL[0] = lState.pred / 32768.0;
            chR[0] = rState.pred / 32768.0;
            const bytes = new Uint8Array(data, 12);
            for (let i = 0; i < nRest; i++) {
                chL[i + 1] = decodeAdpcmNibble(bytes[i] & 0x0f, lState);
                chR[i + 1] = decodeAdpcmNibble((bytes[i] >> 4) & 0x0f, rState);
            }
            const now = ctx.currentTime;
            if (nextPlayTime < now || nextPlayTime > now + 0.25) nextPlayTime = now + 0.035;
            const src = ctx.createBufferSource();
            src.buffer = buf;
            src.connect(gain);
            src.onended = () => {
                try { src.disconnect(); } catch {}
            };
            src.start(nextPlayTime);
            nextPlayTime += buf.duration;
        };
        audioEnabled = true;
        btnAudio?.classList.add('active');
        setLabel(btnAudio, 'Audio ON');
        btnAudio?.setAttribute('aria-pressed', 'true');
        audioSlider.classList.remove('hidden');
    }

    function stopAudio() {
        audioEnabled = false;
        try { audioWs?.close(); } catch {}
        audioWs = null;
        if (gainNode) {
            try { gainNode.disconnect(); } catch {}
            gainNode = null;
        }
        if (audioCtx) {
            const ctx = audioCtx;
            audioCtx = null;
            ctx.close().catch(() => {});
        }
        nextPlayTime = 0;
        btnAudio?.classList.remove('active');
        setLabel(btnAudio, 'Muted');
        btnAudio?.setAttribute('aria-pressed', 'false');
        audioSlider.classList.add('hidden');
    }

    on(btnAudio, 'click', () => {
        if (audioEnabled) stopAudio();
        else startAudio();
        collapseMenu();
    });
    if (audioVol && audioSlider) {
        audioSlider.style.setProperty('--vol', String((audioVol.valueAsNumber || 0) / 100));
    }
    on(audioVol, 'input', () => {
        const value = audioVol.valueAsNumber;
        audioSlider.style.setProperty('--vol', String(value / 100));
        audioSlider.querySelector('.slider-value').textContent = `${value}%`;
        if (gainNode) gainNode.gain.value = value / 100;
    });

    // --- BINARY & JSON INPUT HELPERS ---
    const moveBuf = new Uint8Array(5);
    const btnKeyBuf = new Uint8Array(3);
    const wheelBuf = new Uint8Array(2);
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
        if (trailingMouseTimer) {
            clearTimeout(trailingMouseTimer);
            trailingMouseTimer = null;
        }
        if (pendingMouseX !== null) {
            lastMouseSentAt = performance.now();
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
        const now = performance.now();
        const minInterval = buttonsDown !== 0 ? 12 : 8;
        if (now - lastMouseSentAt >= minInterval) {
            if (trailingMouseTimer) {
                clearTimeout(trailingMouseTimer);
                trailingMouseTimer = null;
            }
            pendingMouseX = pendingMouseY = null;
            lastMouseSentAt = now;
            sendMouseMoveBin(x, y);
        } else {
            pendingMouseX = x;
            pendingMouseY = y;
            if (!trailingMouseTimer) {
                trailingMouseTimer = setTimeout(() => {
                    trailingMouseTimer = null;
                    if (pendingMouseX !== null) {
                        lastMouseSentAt = performance.now();
                        sendMouseMoveBin(pendingMouseX, pendingMouseY);
                        pendingMouseX = pendingMouseY = null;
                    }
                }, minInterval);
            }
        }
    }

    // --- POINTER & PLAIN KEY FORWARDING (ZERO KEY COMBOS) ---
    let buttonsDown = 0;
    const activeKeys = new Set();
    const x11Btn = (b) => (b === 0 ? 1 : b === 1 ? 2 : b === 2 ? 3 : 1);

    function moveToMouse(e) {
        const rect = cachedRect;
        virtualX = Math.max(0, Math.min(screenWidth - 1, Math.round(((e.clientX - rect.left) * screenWidth) / rect.width)));
        virtualY = Math.max(0, Math.min(screenHeight - 1, Math.round(((e.clientY - rect.top) * screenHeight) / rect.height)));
        scheduleMouseMove(virtualX, virtualY);
    }

    on(window, 'mousemove', (e) => {
        if (isModalOpen()) return;
        if (isFpsMode) {
            virtualX = Math.max(0, Math.min(screenWidth - 1, virtualX + e.movementX));
            virtualY = Math.max(0, Math.min(screenHeight - 1, virtualY + e.movementY));
            scheduleMouseMove(virtualX, virtualY);
            return;
        }
        const rect = cachedRect;
        const inside = e.clientX >= rect.left && e.clientX <= rect.right && e.clientY >= rect.top && e.clientY <= rect.bottom;
        if (inside || buttonsDown !== 0) moveToMouse(e);
    });

    on(canvas, 'mousedown', (e) => {
        e.preventDefault();
        canvas.focus();
        const btn = x11Btn(e.button);
        buttonsDown |= 1 << btn;
        if (isFpsMode && document.pointerLockElement !== canvas) canvas.requestPointerLock();
        if (!isFpsMode) moveToMouse(e);
        sendBin3(2, btn, true);
    });

    on(window, 'mouseup', (e) => {
        const btn = x11Btn(e.button);
        const mask = 1 << btn;
        if ((buttonsDown & mask) === 0) return;
        if (!isFpsMode) moveToMouse(e);
        buttonsDown &= ~mask;
        sendBin3(2, btn, false);
    });

    function releaseInputs() {
        buttonsDown = 0;
        for (let b = 1; b <= 5; b++) sendBin3(2, b, false);
        for (const c of activeKeys) sendBin3(3, c, false);
        activeKeys.clear();
    }

    on(window, 'blur', releaseInputs);
    on(canvas, 'contextmenu', (e) => e.preventDefault());
    on(canvas, 'wheel', (e) => {
        e.preventDefault();
        flushPendingMouse();
        if (ws?.readyState !== WebSocket.OPEN) return;
        wheelBuf[0] = 4;
        wheelBuf[1] = e.deltaY < 0 ? 4 : 5;
        ws.send(wheelBuf);
    }, { passive: false });

    on(window, 'keydown', (e) => {
        if (e.code === 'Escape') {
            if (!isHidden(pasteModal)) {
                e.preventDefault();
                closePaste();
                return;
            }
            if (!isHidden(filesDrawer) && !isModalOpen()) {
                e.preventDefault();
                closeFilesDrawer();
                return;
            }
        }
        if (isModalOpen() || document.activeElement !== canvas) return;
        if (['Tab', 'ArrowUp', 'ArrowDown', 'Space', 'Backspace'].includes(e.code)) {
            e.preventDefault();
        }
        const code = keyMap[e.code];
        if (code) {
            activeKeys.add(code);
            sendBin3(3, code, true);
        }
    });

    on(window, 'keyup', (e) => {
        const code = keyMap[e.code];
        if (activeKeys.delete(code)) {
            sendBin3(3, code, false);
        }
    });

    // --- FPS MODE, QUALITY PRESET, GPU FILTER, AUTO-FIT, FULLSCREEN, FLOATING BAR ---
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

    function triggerAutoFitResize() {
        if (!autoFitEnabled) return;
        const dpr = Math.min(window.devicePixelRatio || 1, 2);
        const w = Math.max(800, Math.min(3840, Math.round(window.innerWidth * dpr) & ~1));
        const h = Math.max(600, Math.min(2160, Math.round(window.innerHeight * dpr) & ~1));
        if (w !== screenWidth || h !== screenHeight) sendInput({ type: 'resize', width: w, height: h });
    }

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
        btnFullscreen?.classList.toggle('active', fs);
        setLabel(btnFullscreen, fs ? 'Exit Fullscreen' : 'Fullscreen');
        requestAnimationFrame(refreshCanvasRect);
        if (!fs) {
            for (const c of activeKeys) sendBin3(3, c, false);
            activeKeys.clear();
        }
    });

    let collapseTimer = null;
    const setMenuExpanded = (expanded) => {
        controlBar.classList.toggle('collapsed', !expanded);
        btnToggleMenu.classList.toggle('active', expanded);
        btnToggleMenu.setAttribute('aria-expanded', String(expanded));
    };
    const expandMenu = () => {
        clearTimeout(collapseTimer);
        setMenuExpanded(true);
    };
    const collapseMenu = () => {
        clearTimeout(collapseTimer);
        collapseTimer = setTimeout(() => {
            if (!controlBar.contains(document.activeElement) && !isModalOpen() && isHidden(filesDrawer)) {
                setMenuExpanded(false);
            }
        }, 2500);
    };

    on(btnToggleMenu, 'click', (e) => {
        e.stopPropagation();
        if (controlBar.classList.contains('collapsed')) expandMenu();
        else setMenuExpanded(false);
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

    async function handleFileError(res, action) {
        if (res.status === 401) {
            showToast('Session expired. Please sign in again.');
            location.reload();
            return;
        }
        let detail = String(res.status);
        try {
            const json = await res.json();
            if (json?.error) detail = json.error;
        } catch {}
        showToast(`${action} failed: ${detail}`);
    }

    async function loadFiles(dir) {
        currentFilesDir = dir ?? currentFilesDir;
        try {
            const res = await fetch(`/api/files?dir=${encodeURIComponent(currentFilesDir)}`);
            if (!res.ok) {
                await handleFileError(res, 'Loading files');
                return;
            }
            const data = await res.json();
            currentFilesDir = data.dir;
            filesPathEl.textContent = currentFilesDir ? `~/${currentFilesDir}` : '~';
            filesListEl.innerHTML = '';

            if (!data.entries.length) {
                const empty = document.createElement('div');
                empty.className = 'file-sub files-empty';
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
                    ? '<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M22 19a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h5l2 3h9a2 2 0 0 1 2 2z"/></svg>'
                    : '<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z"/><polyline points="14 2 14 8 20 8"/></svg>';

                const meta = document.createElement('div');
                meta.className = 'file-meta';
                const nameEl = document.createElement(entry.is_dir ? 'button' : 'div');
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
                        try {
                            const r = await fetch(`/api/files?path=${encodeURIComponent(relPath)}`, { method: 'DELETE' });
                            if (r.ok) {
                                showToast(`Deleted ${entry.name}`);
                                loadFiles(currentFilesDir);
                            } else {
                                await handleFileError(r, `Deleting ${entry.name}`);
                            }
                        } catch (err) {
                            showToast(`Deleting ${entry.name} failed: ${err?.message || 'network error'}`);
                        }
                    });
                    acts.append(dlBtn, delBtn);
                }
                row.append(ico, meta, acts);
                filesListEl.appendChild(row);
            }
            springs?.staggerChildren?.(filesListEl, 10, 50, 10);
        } catch (err) {
            showToast(`Loading files failed: ${err?.message || 'network error'}`);
        }
    }

    function uploadSingleFile(file, targetDir) {
        return new Promise((resolve, reject) => {
            const xhr = new XMLHttpRequest();
            xhr.open('POST', `/api/files/upload?dir=${encodeURIComponent(targetDir)}`);
            xhr.setRequestHeader('X-Filename', encodeURIComponent(file.name));
            xhr.upload.onprogress = (ev) => {
                if (ev.lengthComputable) {
                    const pct = Math.min(100, Math.round((ev.loaded / ev.total) * 100));
                    setFilesProgress(pct);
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
            setFilesProgress(0);
            showToast(`Uploading ${file.name} (${fmtBytes(file.size)})...`, 60000);
            try {
                const { ok, status, json } = await uploadSingleFile(file, targetDir);
                if (status === 401) {
                    showToast('Session expired. Please sign in again.');
                    location.reload();
                    return;
                }
                showToast(
                    ok && json.ok ? `Uploaded ${json.name} -> ~/${json.dir || ''}` : `Upload failed: ${json.error || status}`,
                );
            } catch (err) {
                showToast(`Upload error: ${err.message || err}`);
            }
        }
        filesProgress?.classList.add('hidden');
        setFilesProgress(0);
        if (!isHidden(filesDrawer)) loadFiles(currentFilesDir);
    }

    const closeFilesDrawer = () => {
        if (!filesDrawer || isHidden(filesDrawer)) return;
        btnFiles?.classList.remove('active');
        springs?.animateExit(
            filesDrawer,
            () => filesDrawer.classList.add('hidden'),
            { duration: 95, transform: 'translate3d(12px, 0, 0) scale(0.99)' }
        );
    };
    on(btnFiles, 'click', () => {
        const opening = isHidden(filesDrawer) || filesDrawer?.dataset.closing === 'true';
        if (opening) {
            if (filesDrawer) {
                cancelExit(filesDrawer);
                filesDrawer.classList.remove('hidden');
            }
            btnFiles.classList.add('active');
            setMenuExpanded(false);
            $('btn-files-close').focus();
            loadFiles(currentFilesDir);
        } else {
            closeFilesDrawer();
            collapseMenu();
        }
    });
    on($('btn-files-close'), 'click', () => {
        closeFilesDrawer();
        btnToggleMenu.focus();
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
        if (pasteModal) {
            cancelExit(pasteModal);
            pasteModal.classList.remove('hidden');
        }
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
        springs?.animateExit(
            pasteModal,
            () => pasteModal?.classList.add('hidden'),
            { duration: 85, transform: 'translate3d(0, 5px, 0) scale(0.97)' }
        );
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
        if (loginModal) {
            cancelExit(loginModal);
            loginModal.classList.remove('hidden');
        }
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
                btnLogout?.classList.remove('hidden');
                springs?.animateExit(
                    loginModal,
                    () => {
                        loginModal?.classList.add('hidden');
                        connect();
                    },
                    { duration: 85, transform: 'translate3d(0, 5px, 0) scale(0.97)' }
                );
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
        if (locking) return;
        locking = true;
        try {
            const response = await fetch('/api/auth/logout', { method: 'POST', signal: AbortSignal.timeout(5000) });
            if (!response.ok) throw new Error();
            stopAudio();
            ws?.close();
            location.reload();
        } catch {
            locking = false;
            showToast('Could not confirm logout. Please try again.');
            if (ws?.readyState === WebSocket.CLOSED) connect();
        }
    });

    (async () => {
        try {
            const st = await fetch('/api/auth/status').then((r) => r.json());
            if (st.enabled) btnLogout?.classList.remove('hidden');
            if (st.enabled && !st.authenticated) return showLoginModal();
        } catch {}
        connect();
    })();
})();
