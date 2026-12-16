'use strict';

const $ = (id) => document.getElementById(id);
const view = document.body.dataset.view;
const sessionName = document.body.dataset.app;
const scheme = matchMedia('(prefers-color-scheme: dark)');
const themes = ['system', 'light', 'dark'];
let theme = 'system';
try { theme = localStorage.getItem('rustx-portal-theme') || 'system'; } catch {}
function applyTheme() {
    document.documentElement.dataset.theme = theme === 'system' ? (scheme.matches ? 'dark' : 'light') : theme;
    $('theme').textContent = `Theme: ${theme[0].toUpperCase()}${theme.slice(1)}`;
}
if (!themes.includes(theme)) theme = 'system';
applyTheme();
scheme.addEventListener('change', applyTheme);
$('theme').onclick = () => {
    theme = themes[(themes.indexOf(theme) + 1) % themes.length];
    try { localStorage.setItem('rustx-portal-theme', theme); } catch {}
    applyTheme();
};

function message(element, text = '') {
    element.textContent = text;
    element.hidden = !text;
}

async function request(path, method = 'GET', body) {
    const response = await fetch(path, {
        method, cache: 'no-store',
        headers: body === undefined ? undefined : { 'Content-Type': 'application/json' },
        body: body === undefined ? undefined : JSON.stringify(body),
    });
    if (response.status === 204) return null;
    const data = await response.json().catch(() => null);
    if (!response.ok) throw new Error(data?.error || `Request failed (${response.status})`);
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

document.querySelectorAll('[data-close]').forEach((button) => {
    button.onclick = () => $(button.dataset.close).close();
});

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
let installedLoaded = false;
let rendered = '';
const form = $('app-form');
const field = (name) => form.elements.namedItem(name);
const mib = (bytes) => `${Math.round(bytes / 1048576).toLocaleString()} MiB`;

function appURL(port) {
    const url = new URL('/', location.href);
    url.port = port;
    return url.href;
}

function addButton(parent, title, handler) {
    const button = document.createElement('button');
    button.type = 'button';
    button.textContent = title;
    button.onclick = action(handler);
    parent.append(button);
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
    const badge = (text) => {
        const pill = document.createElement('span');
        pill.className = 'pill';
        pill.textContent = text;
        pills.append(pill);
        return pill;
    };
    badge(app.run_mode === 'always_on' ? 'Always-on' : 'On-demand');
    badge(status[0].toUpperCase() + status.slice(1));
    const ram = badge('');
    ram.dataset.ram = app.id;
    card.append(heading, pills);
    if (error) {
        const detail = document.createElement('p');
        detail.className = 'error';
        detail.textContent = error;
        card.append(detail);
    }
    if (!setup.setup_required && app.enabled && error !== 'Port is unavailable') {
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
        addButton(actions, 'Delete', async () => {
            if (!confirm(`Remove ${app.name} from the portal?`)) return;
            await request(`/api/portal/apps/${app.id}`, 'DELETE');
            await refreshApps();
        });
    }
    card.append(actions);
    return card;
}

async function refreshApps() {
    entries = await request('/api/portal/apps');
    const signature = JSON.stringify(entries.map(({ app, status, error }) => [app, status, error]));
    if (rendered !== signature) {
        $('apps').replaceChildren(...entries.map(buildCard));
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
    for (const [index, app] of installed.entries()) {
        $('installed').add(new Option(app.name, `${index}`));
    }
    installedLoaded = true;
}

function nextPort() {
    const used = new Set([setup.port, ...entries.map(({ app }) => app.port)]);
    let port = 8081;
    while (used.has(port)) port++;
    return port;
}

async function editApp(app) {
    editing = app;
    const desktop = app?.id === 'desktop';
    form.reset();
    $('app-title').textContent = app ? 'Edit app' : 'Add app';
    $('discovery').hidden = desktop;
    $('command-field').hidden = desktop;
    field('command').required = !desktop;
    field('name').value = app?.name ?? '';
    field('command').value = app?.command ?? '';
    field('port').value = app?.port ?? nextPort();
    field('run_mode').value = app?.run_mode ?? 'on_demand';
    field('idle_timeout_secs').value = app?.idle_timeout_secs ?? 300;
    field('auto_restart').checked = app?.auto_restart ?? false;
    field('enabled').checked = app?.enabled ?? true;
    message($('app-error'));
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
    if (selected?.icon) app.icon = selected.icon;
    await request(`/api/portal/apps${editing ? `/${editing.id}` : ''}`, editing ? 'PUT' : 'POST', app);
    $('app-dialog').close();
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
    $('panel').hidden = false;
    if (setup.setup_required) {
        $('app-info').textContent = 'Add installed apps or custom commands before finishing setup.';
    } else {
        const desktop = setup.mode === 'desktop';
        $('active-mode').textContent = desktop ? 'Desktop Mode' : 'App Portal Mode';
        $('switch-mode').textContent = desktop ? 'Switch to App Portal Mode' : 'Make Desktop Mode primary';
        $('open-primary').hidden = !desktop;
    }
    async function refresh() {
        if (!document.hidden) {
            try {
                await refreshApps();
                if (!setup.setup_required) await refreshStats();
            } catch (error) {
                message($('notice'), error.message);
            }
        }
        setTimeout(refresh, 4000);
    }
    await refresh();
}

init().catch((error) => message($('notice'), error.message));
