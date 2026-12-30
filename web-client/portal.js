'use strict';

const $ = (id) => document.getElementById(id);
const springs = window.RustXSprings;
const view = document.body.dataset.view;
const sessionName = document.body.dataset.app;
const scheme = matchMedia('(prefers-color-scheme: dark)');
const themes = ['system', 'light', 'dark'];
let theme = 'system';
try { theme = localStorage.getItem('rustx-portal-theme') || 'system'; } catch {}
function applyTheme() {
    document.documentElement.dataset.theme = theme === 'system' ? (scheme.matches ? 'dark' : 'light') : theme;
    const btn = $('theme');
    const lbl = btn.querySelector('.theme-label') || btn;
    lbl.textContent = `Theme: ${theme[0].toUpperCase()}${theme.slice(1)}`;
}
if (!themes.includes(theme)) theme = 'system';
applyTheme();
scheme.addEventListener('change', applyTheme);
$('theme').onclick = () => {
    theme = themes[(themes.indexOf(theme) + 1) % themes.length];
    try { localStorage.setItem('rustx-portal-theme', theme); } catch {}
    applyTheme();
};

springs?.bindScrollHeader(window, document.querySelector('.adw-headerbar'), 4);
springs?.bindPress?.(document);

function message(element, text = '') {
    element.textContent = text;
    element.hidden = !text;
}

async function request(path, method = 'GET', body) {
    const response = await fetch(path, {
        method, cache: 'no-store',
        signal: AbortSignal.timeout(25000),
        headers: body === undefined ? undefined : { 'Content-Type': 'application/json' },
        body: body === undefined ? undefined : JSON.stringify(body),
    });
    if (response.status === 204) return null;
    const data = await response.json().catch(() => null);
    if (!response.ok) {
        if (response.status === 401 && !path.startsWith('/api/auth/')) {
            location.reload();
        }
        const error = new Error(data?.error || `Request failed (${response.status})`);
        error.status = response.status;
        throw error;
    }
    return data;
}

function action(handler, errorBox = $('notice')) {
    return async (event) => {
        event.preventDefault();
        const button = event.submitter || (event.currentTarget.tagName === 'BUTTON' ? event.currentTarget : null);
        if (button) button.disabled = true;
        message(errorBox);
        try { await handler(event); }
        catch (error) { message(errorBox, error.message); }
        finally { if (button) button.disabled = false; }
    };
}

function cancelExit(el) {
    if (!el) return;
    if (springs?.cancelExit) springs.cancelExit(el);
    else {
        delete el.dataset.closing;
        el.classList.remove('is-exiting');
    }
}

function closeDialog(dialog) {
    if (!dialog?.open || dialog.dataset.closing === 'true') return;
    springs?.animateExit(dialog, () => dialog.close(), { className: 'is-exiting', duration: 85 });
}

document.querySelectorAll('[data-close], [data-dismiss]').forEach((button) => {
    button.onclick = () => closeDialog($(button.dataset.close || button.dataset.dismiss));
});
for (const id of ['app-dialog', 'password-dialog']) {
    const dlg = $(id);
    if (dlg) {
        dlg.addEventListener('cancel', (event) => {
            event.preventDefault();
            closeDialog(dlg);
        });
    }
}

$('login-form').onsubmit = action(async () => {
    await request('/api/auth/login', 'POST', { password: $('login-password').value });
    location.reload();
});
$('logout').onclick = action(async () => {
    await request('/api/auth/logout', 'POST');
    location.reload();
});

function sessionPage(title, detail) {
    $('session-title').textContent = title;
    $('session-detail').textContent = detail;
    $('session-page').hidden = false;
}

let setup;
let entries = [];
let installed = [];
let editing = null;
let pinnedFromStore = null;
let installedLoaded = false;
let rendered = '';
let lastStoreSig = '';
const form = $('app-form');
const field = (name) => form.elements.namedItem(name);
const mib = (bytes) => `${Math.round(bytes / 1048576).toLocaleString()} MiB`;

function syncViewIndicator() {
    const nav = $('panel-nav');
    if (!nav || nav.hidden) return;
    const active = nav.querySelector('[aria-pressed="true"]');
    if (active) springs?.updateIndicator(nav, active);
}
window.addEventListener('resize', syncViewIndicator, { passive: true });
document.fonts?.ready?.then(syncViewIndicator);

function appURL(port) {
    const url = new URL('/', location.href);
    url.port = port;
    return url.href;
}

function addButton(parent, title, handler, errorBox) {
    const button = document.createElement('button');
    button.type = 'button';
    button.textContent = title;
    button.onclick = action(handler, errorBox);
    parent.append(button);
    return button;
}

function statusPillClass(status) {
    if (status === 'running') return 'pill pill-running';
    if (status === 'starting') return 'pill pill-starting';
    if (status === 'failed' || status === 'error') return 'pill pill-error';
    return 'pill pill-muted';
}

function buildCard(entry) {
    const { app, status, error } = entry;
    const card = document.createElement('article');
    card.className = app.id === 'desktop' ? 'card desktop' : 'card';
    const heading = document.createElement('h3');
    heading.textContent = app.name;
    const pills = document.createElement('div');
    const actions = document.createElement('div');
    pills.className = actions.className = 'actions';
    const badge = (text, cls = 'pill') => {
        const pill = document.createElement('span');
        pill.className = cls;
        pill.textContent = text;
        pills.append(pill);
        return pill;
    };
    badge(app.run_mode === 'always_on' ? 'Always-on' : 'On-demand');
    badge(status[0].toUpperCase() + status.slice(1), statusPillClass(status));
    const ram = badge('', 'pill numeric');
    ram.dataset.ram = app.id;
    card.append(heading, pills);
    if (error) {
        const detail = document.createElement('p');
        detail.className = 'error';
        detail.textContent = error;
        card.append(detail);
    }
    if (!setup.setup_required && app.enabled && status !== 'stopping' && error !== 'Port is unavailable') {
        const link = document.createElement('a');
        link.href = appURL(app.port);
        link.textContent = `Open :${app.port}`;
        link.className = 'button primary';
        link.target = '_blank';
        link.rel = 'noopener';
        actions.append(link);
        const control = (name) => addButton(actions, name, async () => {
            await request(`/api/portal/apps/${app.id}/${name.toLowerCase()}`, 'POST', {});
            await refreshApps();
        });
        if (status === 'running' || status === 'starting') {
            control('Stop');
            control('Restart');
        } else {
            control('Start');
        }
    }
    addButton(actions, 'Edit', () => editApp(app));
    if (app.id !== 'desktop') {
        const del = addButton(actions, 'Delete', async () => {
            if (!confirm(`Remove ${app.name} from the portal?`)) return;
            await request(`/api/portal/apps/${app.id}`, 'DELETE');
            await refreshApps();
        });
        del.classList.add('destructive-btn');
    }
    card.append(actions);
    return card;
}

async function refreshApps() {
    entries = await request('/api/portal/apps');
    const signature = JSON.stringify(entries.map(({ app, status, error }) => [app, status, error]));
    if (rendered !== signature) {
        $('apps').replaceChildren(...entries.map(buildCard));
        springs?.staggerChildren($('apps'), 12, 60, 10);
        rendered = signature;
    }
    [...$('apps').querySelectorAll('[data-ram]')].forEach((pill, index) => {
        const entry = entries[index];
        pill.textContent = `${mib(entry.ram_bytes)} · ${entry.clients} connected`;
    });
}

async function loadInstalled() {
    if (installedLoaded) return;
    installed = await request('/api/portal/installed');
    $('installed').length = 1;
    for (const [index, app] of installed.entries()) {
        $('installed').add(new Option(app.name, `${index}`));
    }
    installedLoaded = true;
}

async function editApp(app, prefill = null) {
    const port = app?.port ?? await request('/api/portal/apps/next-port');
    editing = app;
    pinnedFromStore = prefill;
    const desktop = app?.id === 'desktop';
    form.reset();
    $('app-title').textContent = app ? 'Edit app' : 'Add app';
    $('discovery').hidden = desktop;
    $('command-field').hidden = desktop;
    field('command').required = !desktop;
    field('name').value = app?.name ?? prefill?.name ?? '';
    field('command').value = app?.command ?? prefill?.exec ?? '';
    field('port').value = port;
    field('run_mode').value = app?.run_mode ?? 'on_demand';
    field('idle_timeout_secs').value = app?.idle_timeout_secs ?? 300;
    field('auto_restart').checked = app?.auto_restart ?? true;
    $('reopen-label').textContent = desktop ? 'Restart if the desktop session exits' : 'Reopen automatically if closed';
    field('enabled').checked = app?.enabled ?? true;
    message($('app-error'));
    cancelExit($('app-dialog'));
    $('app-dialog').showModal();
    if (!desktop) {
        try { await loadInstalled(); }
        catch (error) { message($('app-error'), `Installed apps unavailable: ${error.message}`); }
    }
}

$('installed').onchange = () => {
    const app = installed[$('installed').value];
    if (app) {
        field('name').value = app.name;
        field('command').value = app.command;
    }
};

$('add').onclick = action(() => editApp(null));
form.onsubmit = action(async () => {
    const app = {
        ...editing,
        id: editing?.id ?? `app-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`,
        name: field('name').value,
        command: field('command').value,
        port: field('port').valueAsNumber,
        run_mode: field('run_mode').value,
        idle_timeout_secs: field('idle_timeout_secs').valueAsNumber,
        auto_restart: field('auto_restart').checked,
        enabled: field('enabled').checked,
    };
    const selected = installed[$('installed').value];
    const icon = selected?.icon || pinnedFromStore?.icon;
    if (icon) app.icon = icon;
    await request(`/api/portal/apps${editing ? `/${editing.id}` : ''}`, editing ? 'PUT' : 'POST', app);
    closeDialog($('app-dialog'));
    await refreshApps();
}, $('app-error'));

$('setup-form').onsubmit = action(async () => {
    const mode = new FormData($('setup-form')).get('mode');
    const password = $('setup-password').value || undefined;
    await request('/api/portal/setup', 'POST', { mode, password });
    location.assign('/');
});
$('switch-mode').onclick = action(async () => {
    const mode = setup.mode === 'desktop' ? 'portal' : 'desktop';
    if (mode === 'portal' && !confirm('Switch to App Portal Mode and close the primary desktop?')) return;
    await request('/api/portal/mode', 'PUT', { mode });
    location.assign('/');
});
$('edit-password').onclick = () => {
    $('password-form').reset();
    message($('password-error'));
    cancelExit($('password-dialog'));
    $('password-dialog').showModal();
};
$('password-form').onsubmit = action(async () => {
    const password = $('new-password').value;
    if (!password && !confirm('Remove password protection from the Control Panel and all app ports?')) return;
    await request('/api/portal/password', 'PUT', { password });
    location.reload();
}, $('password-error'));

async function refreshStats() {
    const stats = await request('/api/portal/stats');
    const cpu = stats.cpu_percent == null ? `${stats.logical_cpus} CPUs` : `${Math.round(stats.cpu_percent)}% CPU`;
    const used = Math.max(0, stats.ram_total_bytes - stats.ram_available_bytes);
    $('stats').textContent = `${stats.hostname} · ${cpu} · ${mib(used)} / ${mib(stats.ram_total_bytes)} RAM`;
}

const updatePath = '/api/portal/update';
const delay = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
let updateState;
let watchingUpdate = false;

function renderUpdate() {
    const state = updateState?.state;
    const version = updateState?.local_version || 'Unknown';
    const labels = {
        idle: 'Check for a newer version',
        checking: 'Checking GitHub…',
        up_to_date: 'Up to date',
        available: 'Update available',
        applying: 'Updating & restarting…',
        applied: 'Waiting for restart…',
        error: 'Update error',
    };
    const detail = updateState?.apply_error
        || (['up_to_date', 'available', 'error'].includes(state) && updateState.last_check_output)
        || labels[state] || 'Check for a newer version';
    $('update-status').textContent = `Version: ${version} · ${detail}`;
    $('check-update').disabled = watchingUpdate;
    $('apply-update').hidden = state !== 'available';
    $('apply-update').disabled = watchingUpdate;
}

async function watchUpdate(bootId, restarting) {
    const deadline = Date.now() + (restarting ? 10 * 60_000 : 35_000);
    if (restarting) message($('update-banner'), 'Updating & restarting… The Control Panel will reconnect automatically.');
    while (Date.now() < deadline) {
        await delay(1500);
        try {
            if (restarting) await request('/api/auth/status');
            updateState = await request(updatePath);
            if (restarting && updateState.boot_id !== bootId) {
                location.reload();
                return;
            }
            renderUpdate();
            if (restarting ? updateState.apply_error : updateState.state !== 'checking') {
                message($('update-banner'));
                return;
            }
        } catch (error) {
            if (restarting && [401, 404].includes(error.status)) {
                // A replacement daemon can invalidate cookies or omit the update route.
                const auth = await request('/api/auth/status').catch(() => null);
                if (auth) {
                    location.reload();
                    return;
                }
            }
        }
    }
    message($('update-banner'), restarting
        ? 'The restart has not been confirmed. Check the server’s updater log.'
        : 'The update check did not respond. Try again.');
}

async function updateOperation(operation) {
    if (watchingUpdate) return;
    watchingUpdate = true;
    message($('notice'));
    renderUpdate();
    try {
        if (!updateState) updateState = await request(updatePath);
        if (operation) {
            if (operation === 'apply' && !confirm('Update RustX and restart the service? Open sessions will close.')) return;
            await request(`${updatePath}/${operation}`, 'POST');
            updateState.state = operation === 'apply' ? 'applying' : 'checking';
        }
        renderUpdate();
        if (['checking', 'applying', 'applied'].includes(updateState.state)) {
            await watchUpdate(updateState.boot_id, updateState.state !== 'checking');
        }
    } catch (error) {
        message($('notice'), error.message);
    } finally {
        watchingUpdate = false;
        renderUpdate();
    }
}

$('check-update').onclick = () => updateOperation('check');
$('apply-update').onclick = () => updateOperation('apply');

const storePath = '/api/portal/store';
const categories = {
    all: 'All', installed: 'Installed', browsers: 'Browsers', dev: 'Dev',
    system: 'System', media: 'Media', files: 'Files', graphics: 'Graphics',
    office: 'Office', comms: 'Comms', security: 'Security',
};
let storeCatalog;
let storeJob;
let storeTimer;
let storeOpen = false;
let category = 'all';

for (const [key, label] of Object.entries(categories)) {
    const chip = addButton($('categories'), label, () => {
        category = key;
        renderStore();
    }, $('store-error'));
    chip.dataset.category = key;
    chip.setAttribute('aria-pressed', key === category);
}

function storeCard(item, bundle) {
    const card = document.createElement('article');
    card.className = 'card';
    const heading = document.createElement('div');
    heading.className = 'store-heading';
    const title = document.createElement('h3');
    title.textContent = item.name;
    const badge = document.createElement('span');
    const monogram = document.createElement('span');
    badge.className = 'store-icon';
    badge.setAttribute('aria-hidden', 'true');
    monogram.textContent = bundle ? '✦' : item.badge || item.name.slice(0, 1);
    badge.append(monogram);
    if (!bundle && typeof item.icon === 'string' && /^[a-z\d_-][a-z\d_.-]*$/i.test(item.icon)) {
        const img = document.createElement('img');
        img.alt = '';
        img.loading = 'lazy';
        const stem = item.icon.replace(/\.(svg|png)$/, '');
        const png = item.icon.endsWith('.png');
        img.src = `${storePath}/icon/${stem}.${png ? 'png' : 'svg'}`;
        img.onerror = () => {
            img.onerror = () => img.remove();
            img.src = `${storePath}/icon/${stem}.${png ? 'svg' : 'png'}`;
        };
        img.onload = () => {
            img.classList.add('loaded');
            monogram.remove();
        };
        badge.append(img);
    }
    heading.append(badge, title);
    const desc = document.createElement('p');
    desc.className = 'muted';
    desc.textContent = item.desc;
    card.append(heading, desc);

    const isInstalled = Object.hasOwn(storeCatalog.installed, item.id);
    const bundleInstalled = bundle && item.apps.length > 0
        && item.apps.every((id) => Object.hasOwn(storeCatalog.installed, id));
    if (isInstalled || bundleInstalled) {
        const pill = document.createElement('span');
        pill.className = 'pill pill-installed';
        const version = storeCatalog.installed[item.id]?.version;
        pill.textContent = version ? `Installed · ${version}` : 'Installed';
        card.append(pill);
    }
    const actions = document.createElement('div');
    actions.className = 'actions';
    if (!bundleInstalled) {
        const operation = isInstalled ? 'remove' : 'install';
        const button = addButton(actions, isInstalled ? 'Remove' : bundle ? 'Install bundle' : 'Install', async () => {
            if (isInstalled && !confirm(`Remove ${item.name} from this server?`)) return;
            await request(`${storePath}/${operation}`, 'POST', isInstalled ? { id: item.id } : { ids: [item.id] });
            await refreshStoreJob();
        }, $('store-error'));
        button.classList.toggle('primary', !isInstalled);
        button.classList.toggle('destructive-btn', isInstalled);
        button.disabled = storeJob?.status === 'running';
    }
    if (isInstalled && !item.terminal && item.exec) {
        addButton(actions, 'Pin to Portal', () => editApp(null, item), $('store-error'));
    }
    card.append(actions);
    return card;
}

function renderStore() {
    for (const chip of $('categories').children) {
        chip.setAttribute('aria-pressed', chip.dataset.category === category);
    }
    if (!storeCatalog) return;
    const query = $('store-search').value.trim().toLowerCase();
    const matches = (item) => `${item.name} ${item.desc} ${item.id}`.toLowerCase().includes(query);
    const apps = storeCatalog.apps.filter((app) => matches(app) && (
        category === 'all' || category === app.category
        || (category === 'installed' && Object.hasOwn(storeCatalog.installed, app.id))
    ));
    const bundles = category === 'all' ? storeCatalog.bundles.filter(matches) : [];
    $('pkg-manager').textContent = storeCatalog.pkg_mgr;
    const sig = `${category}|${query}|${bundles.map((b) => b.id).join(',')}|${apps.map((a) => a.id).join(',')}|${Object.keys(storeCatalog.installed).join(',')}|${storeJob?.status || ''}`;
    $('bundles').replaceChildren(...bundles.map((bundle) => storeCard(bundle, true)));
    $('bundle-section').hidden = !bundles.length;
    $('store-apps').replaceChildren(...apps.map((app) => storeCard(app, false)));
    if (sig !== lastStoreSig) {
        springs?.staggerChildren($('bundles'), 10, 40, 8);
        springs?.staggerChildren($('store-apps'), 8, 48, 10);
        lastStoreSig = sig;
    }
    message($('store-status'), apps.length || bundles.length ? '' : 'No matching apps or bundles.');
}

async function fetchCatalog(refresh = false) {
    const button = $('refresh-store');
    button.disabled = true;
    if (!storeCatalog) message($('store-status'), 'Loading catalog…');
    try {
        storeCatalog = await request(`${storePath}/catalog${refresh ? '?refresh=1' : ''}`);
        renderStore();
    } finally {
        button.disabled = false;
        if (!storeCatalog) message($('store-status'));
    }
}

let storeJobRequest;
async function pollStoreJob() {
    clearTimeout(storeTimer);
    try {
        const last = storeJob;
        storeJob = await request(`${storePath}/job`);
        const running = storeJob.status === 'running';
        const panel = $('store-job');
        panel.hidden = storeJob.status === 'idle';
        if (panel.hidden) return;
        if (last?.id !== storeJob.id) panel.open = true;
        const targets = storeJob.targets.map((id) => {
            const item = storeCatalog?.apps.find((app) => app.id === id)
                || storeCatalog?.bundles.find((bundle) => bundle.id === id);
            return item?.name || id;
        });
        const status = { running: 'In progress', succeeded: 'Completed', failed: 'Failed' };
        $('store-job-title').textContent = `${storeJob.operation === 'remove' ? 'Remove' : 'Install'} · ${targets.join(', ')} · ${status[storeJob.status]}`;
        const log = $('store-log');
        const follow = log.scrollHeight - log.scrollTop - log.clientHeight < 24;
        const text = storeJob.lines.join('\n');
        if (log.textContent !== text) {
            log.textContent = text;
            if (follow) log.scrollTop = log.scrollHeight;
        }
        if (last?.status !== storeJob.status) renderStore();
        if (!running && (last?.id !== storeJob.id || last?.status === 'running')) {
            installedLoaded = false;
            await fetchCatalog();
        }
    } finally {
        clearTimeout(storeTimer);
        if (storeOpen) {
            const interval = storeJob?.status === 'running' ? 1200 : 5000;
            storeTimer = setTimeout(resumeStorePolling, interval);
        }
    }
}

function refreshStoreJob() {
    storeJobRequest ??= pollStoreJob().finally(() => { storeJobRequest = null; });
    return storeJobRequest;
}

function resumeStorePolling() {
    if (!storeOpen) return;
    if (document.hidden) {
        storeTimer = setTimeout(resumeStorePolling, 5000);
        return;
    }
    refreshStoreJob().catch((error) => message($('store-error'), error.message));
}

function triggerViewEnter(el) {
    if (!el || springs?.isConstrained?.() || springs?.prefersReducedMotion?.()) return;
    el.classList.remove('view-enter');
    void el.offsetWidth;
    el.classList.add('view-enter');
}

function showSection(store) {
    storeOpen = store;
    $('show-apps').setAttribute('aria-pressed', !store);
    $('show-store').setAttribute('aria-pressed', store);
    syncViewIndicator();
    const target = store ? $('store-view') : $('apps-view');
    $('apps-view').hidden = store;
    $('store-view').hidden = !store;
    triggerViewEnter(target);
    clearTimeout(storeTimer);
    if (store) {
        if (!storeCatalog) fetchCatalog().catch((error) => message($('store-error'), error.message));
        resumeStorePolling();
    }
}

$('show-apps').onclick = () => showSection(false);
$('show-store').onclick = () => showSection(true);
$('store-search').oninput = renderStore;
$('refresh-store').onclick = action(() => fetchCatalog(true), $('store-error'));

async function init() {
    if (view === 'setup-pending') {
        sessionPage('Finish setup first', 'Open the Control Panel to choose a mode and enable sessions.');
        return;
    }
    if (view === 'failed') {
        sessionPage(`Could not start ${sessionName}`, 'Retry or check the session status in the Control Panel.');
        $('retry').hidden = false;
        return;
    }
    if (view === 'starting') {
        sessionPage(`Starting ${sessionName}…`, 'This page will open the session when it is ready.');
        setTimeout(() => location.replace('/'), 1200);
        return;
    }
    const auth = await request('/api/auth/status');
    if (auth.enabled && !auth.authenticated) {
        if (sessionName) $('login-title').textContent = `Unlock ${sessionName}`;
        $('login').hidden = false;
        $('login-password').focus();
        return;
    }
    if (view === 'open') {
        location.reload();
        return;
    }
    $('logout').hidden = !auth.enabled;
    setup = await request('/api/portal/setup');
    $('welcome').hidden = !setup.setup_required;
    $('dashboard').hidden = setup.setup_required;
    $('panel-nav').hidden = setup.setup_required;
    $('panel').hidden = false;
    syncViewIndicator();
    if (setup.setup_required) {
        $('app-info').textContent = 'Add installed apps or custom commands before finishing setup.';
    } else {
        const desktop = setup.mode === 'desktop';
        $('active-mode').textContent = desktop ? 'Desktop Mode' : 'App Portal Mode';
        $('switch-mode').textContent = desktop ? 'Switch to App Portal Mode' : 'Make Desktop Mode primary';
        $('open-primary').hidden = !desktop;
        updateOperation();
    }
    let pollFailures = 0;
    const nextPollDelay = () => {
        if (pollFailures === 0) return 4000;
        const base = Math.min(60000, 4000 * Math.pow(2, Math.min(pollFailures, 4)));
        return Math.round(base * (0.8 + Math.random() * 0.4));
    };
    async function refresh() {
        if (!document.hidden && !['applying', 'applied'].includes(updateState?.state)) {
            try {
                if (!storeOpen) await refreshApps();
                if (!setup.setup_required) await refreshStats();
                pollFailures = 0;
            } catch (error) {
                pollFailures++;
                message($('notice'), error.message);
            }
        }
        setTimeout(refresh, nextPollDelay());
    }
    await refresh();
}

init().catch((error) => message($('notice'), error.message));
