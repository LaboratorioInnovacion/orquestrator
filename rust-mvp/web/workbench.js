import {setupImprovements} from './workbench-improvements.js';
import {setupGitActions} from './workbench-git.js';
import {setupEditor} from './workbench-editor.js';

const $ = id => document.getElementById(id);
const encoder = new TextEncoder();

export function setupWorkbench(api) {
  const section = $('workbench');
  const screen = $('terminal-screen');
  const status = $('terminal-status');
  const dialog = $('terminal-ssh-dialog');
  const sshPassword = $('terminal-ssh-password');
  const directory = $('workbench-directory');
  const editor = setupEditor(api);
  const remoteDialog = $('workspace-ssh-dialog');
  const remotePath = $('workspace-ssh-path');
  const remotePassword = $('workspace-ssh-password');
  const closeRemote = $('workspace-ssh-close');
  let remoteTarget;
  let remoteVersion = 0;
  let editorScope;
  const directoryStatus = $('workbench-directory-status');
  const improvements = setupImprovements(api, {
    source: () => directory.value.trim(),
    hasDraft: editor.hasDraft,
    goChat: () => $('show-chat').click(),
    open: (path, showChanges) => {
      if (!editor.openRoot(path)) return;
      editorScope = undefined;
      closeRemote.hidden = true;
      directoryStatus.hidden = true;
      directory.value = path;
      gitActions.reset();
      if (showChanges) void git('diff');
    },
  });

  $('workbench-folder-open').onclick = () => {
    const folder = directory.value.trim();
    if (!folder) {
      directoryStatus.textContent = 'Ingresá la ruta absoluta del proyecto local.';
      directoryStatus.hidden = false;
      directory.focus();
      return;
    }
    if (editor.openRoot(folder)) {
      editorScope = undefined;
      closeRemote.hidden = true;
      directoryStatus.hidden = true;
    }
  };

  const worktree = $('workbench-worktree');
  let worktreeVersion = 0;
  worktree.onclick = async () => {
    const folder = directory.value.trim();
    if (!folder) {
      directoryStatus.textContent = 'Ingresá la carpeta raíz del repositorio local.';
      directoryStatus.hidden = false;
      directory.focus();
      return;
    }
    const ticket = ++worktreeVersion;
    worktree.disabled = true;
    directoryStatus.textContent = 'Creando una copia desde el último commit…';
    directoryStatus.hidden = false;
    try {
      const created = await api('/workbench/git/worktree', {directory:folder});
      if (ticket !== worktreeVersion) return;
      directoryStatus.textContent = 'Copia creada en ' + created.directory + ' · Rama ' + created.branch;
      if (directory.value.trim() !== folder || !editor.openRoot(created.directory)) return;
      editorScope = undefined;
      closeRemote.hidden = true;
      directory.value = created.directory;
      gitActions.reset();
    } catch (error) {
      if (ticket === worktreeVersion) directoryStatus.textContent = error.message;
    } finally {
      if (ticket === worktreeVersion) worktree.disabled = false;
    }
  };

  async function remoteWorkspace(session, showWorkspace, stillCurrent) {
    const version = ++remoteVersion;
    const target = await api('/sessions/' + session + '/server');
    if (version !== remoteVersion || !stillCurrent()) return;
    if (!target) throw new Error('El chat ya no está vinculado a un servidor.');
    remoteTarget = {session, revision:target.revision, label:target.name + ' · ' + target.username + '@' + target.host};
    remotePassword.value = '';
    remotePassword.disabled = Boolean(target.via);
    $('workspace-ssh-password-label').hidden = remotePassword.disabled;
    $('workspace-ssh-target').textContent = remoteTarget.label + ':' + target.port +
      (target.via ? ' · vía ' + target.via : '');
    if (!remoteDialog.open) remoteDialog.showModal();
    remotePath.focus();
    $('workspace-ssh-form').onsubmit = event => {
      event.preventDefault();
      if (!remoteTarget || !stillCurrent()) { remoteDialog.close(); return; }
      const {session, revision, label} = remoteTarget;
      const password = remotePassword.value || null;
      const folder = remotePath.value.trim();
      if (!folder.startsWith('/')) {
        remotePath.setCustomValidity('Ingresá una ruta absoluta del VPS, que empieza con /.');
        remotePath.reportValidity();
        return;
      }
      const scope = {};
      let queue = Promise.resolve();
      const transport = (route, body, method) => {
        const {directory, path = '', file, view, revision:expected, text} = body;
        const base = '/sessions/' + encodeURIComponent(session) + '/workspace';
        const check = () => {
          if (editorScope !== scope) throw new Error('El proyecto SSH está cerrado.');
        };
        if (route === '/workbench/proposals') {
          check();
          return api(base + '/proposals', {...body, revision, password});
        }
        if (route === '/workbench/discard-proposal') {
          check();
          return api(base + '/proposals/' + encodeURIComponent(body.id), undefined, 'DELETE');
        }
        if (route === '/workbench/apply-proposal') {
          check();
          return api(base + '/proposals/' + encodeURIComponent(body.id) + '/apply', {password});
        }
        let operation;
        if (route === '/workbench/search') operation = {kind:'search', query:body.query};
        else if (route === '/workbench/files') operation = {kind:'list'};
        else if (route === '/workbench/git') operation = {kind:'diff', staged:view === 'staged'};
        else if (method === 'PUT') operation = {kind:'save', revision:expected, text};
        else operation = {kind:'open'};
        const result = queue.then(() => {
          check();
          return api(base, {
            revision, password, directory, path:file ?? path, operation,
          });
        });
        queue = result.catch(() => {});
        return result;
      };
      if (!editor.openRoot(folder, transport, label + ' · ' + folder, true)) return;
      editorScope = scope;
      closeRemote.hidden = false;
      directoryStatus.hidden = true;
      remoteDialog.close();
      showWorkspace();
    };
  }

  remotePath.oninput = () => remotePath.setCustomValidity('');
  directory.addEventListener('input', () => { directoryStatus.hidden = true; });
  $('workspace-ssh-cancel').onclick = () => remoteDialog.close();
  remoteDialog.addEventListener('close', () => { remoteTarget = undefined; remotePassword.value = ''; });
  closeRemote.onclick = () => {
    if (!editor.canLeave()) return;
    editorScope = undefined;
    editor.reset();
    closeRemote.hidden = true;
  };
  const entries = new Map();
  let active;
  let term;
  let fit;
  let polling;
  let pending;
  let openVersion = 0;
  let tabVersion = 0;
  let gitVersion = 0;
  const gitActions = setupGitActions(api, directory, () => git('status'));
  let sshTarget;
  let openingSsh = false;

  function renderTabs() {
    $('terminal-tabs').replaceChildren(...[...entries.values()].map(entry => {
      const tab = document.createElement('button');
      tab.type = 'button';
      tab.className = 'secondary';
      tab.textContent = entry.label;
      tab.setAttribute('aria-pressed', String(active?.id === entry.id));
      tab.onclick = () => activate(entry);
      return tab;
    }));
    $('terminal-close').disabled = !active;
    $('terminal-interrupt').disabled = !active || active.closed;
    $('terminal-tab-key').disabled = !active || active.closed;
  }

  function size() {
    return {rows:Math.max(3, Math.min(240, term?.rows || 24)),
      cols:Math.max(10, Math.min(400, term?.cols || 80))};
  }

  function resize(announce = true) {
    if (section.hidden || !term || !screen.clientWidth) return;
    fit.fit();
    const next = size();
    if (announce && active && !active.closed) {
      const key = next.rows + ':' + next.cols;
      if (active.sizeKey === key) return;
      active.sizeKey = key;
      void api('/terminals/' + active.id + '/resize', next).catch(() => {});
    }
  }

  function ensureTerminal() {
    if (term) return;
    term = new globalThis.Terminal({
      fontFamily:'Consolas, Menlo, monospace', fontSize:14, cursorBlink:true,
      scrollback:1000, allowProposedApi:false,
      theme:{background:'#101817', foreground:'#e4efeb', cursor:'#a6dfcc'},
    });
    fit = new globalThis.FitAddon.FitAddon();
    term.loadAddon(fit);
    term.open(screen);
    term.onData(send);
    new ResizeObserver(() => resize()).observe(screen);
  }

  function show(chat, objective) {
    improvements.show(chat, objective);
    section.hidden = false;
    ensureTerminal();
    resize(false);
    if (active) activate(active);
    else renderTabs();
    const view = tabVersion;
    void api('/terminals').then(terminals => {
      if (section.hidden || view !== tabVersion) return;
      const known = new Set(terminals.map(entry => entry.id));
      for (const id of entries.keys()) if (!known.has(id)) entries.delete(id);
      for (const entry of terminals) {
        const previous = entries.get(entry.id);
        if (previous) Object.assign(previous, entry);
        else entries.set(entry.id, entry);
      }
      if (active && !entries.has(active.id)) {
        polling?.abort();
        active = undefined;
        term.reset();
        status.textContent = 'La sesión anterior ya no está disponible.';
      }
      if (!active && entries.size) activate(entries.values().next().value);
      else renderTabs();
    }).catch(error => {
      if (!section.hidden && view === tabVersion) status.textContent = error.message;
    });
  }

  function hide() {
    improvements.hide();
    polling?.abort();
    polling = undefined;
    section.hidden = true;
  }

  function activate(entry) {
    active = entry;
    active.sizeKey = undefined;
    polling?.abort();
    const reader = new AbortController();
    polling = reader;
    term.reset();
    term.clear();
    status.textContent = entry.label;
    renderTabs();
    resize();
    term.focus();
    void (async () => {
      let after = 0;
      while (!reader.signal.aborted) {
        try {
          const out = await api('/terminals/' + entry.id + '?after=' + after, undefined, 'GET', reader.signal);
          if (reader.signal.aborted) return;
          if (out.gap) {
            term.reset();
            term.writeln('El registro anterior se recortó.');
          }
          if (out.data) {
            const data = Uint8Array.from(atob(out.data), char => char.charCodeAt(0));
            // Wait for rendering before fetching the next batch from a busy terminal.
            await new Promise(resolve => term.write(data, resolve));
          }
          after = out.cursor;
          if (out.closed && !reader.signal.aborted) {
            entry.closed = true;
            status.textContent = entry.label + ' · Sesión terminada';
            renderTabs();
            break;
          }
        } catch (error) {
          if (!reader.signal.aborted) {
            status.textContent = 'No se puede leer esta sesión. Volvé a seleccionar su pestaña para reconectar.';
          }
          break;
        }
      }
    })();
  }

  function send(data) {
    const entry = active;
    if (!entry || entry.closed || !data || section.hidden) return;
    if (encoder.encode(data).length > 65536) {
      status.textContent = 'El texto pegado supera el límite de 64 KiB.';
      return;
    }
    const chars = [...data];
    const chunks = [];
    for (let index = 0; index < chars.length; index += 1024) {
      chunks.push(chars.slice(index, index + 1024).join(''));
    }
    const before = pending ?? Promise.resolve();
    pending = before.then(async () => {
      for (const chunk of chunks) {
        if (!entries.has(entry.id) || entry.closed) return;
        await api('/terminals/' + entry.id + '/input', {data:chunk});
      }
    }).catch(error => {
      if (active === entry) status.textContent = error.message;
    });
  }

  async function start(target) {
    const view = ++openVersion;
    tabVersion++;
    status.textContent = target.kind === 'ssh' ? 'Abriendo la terminal SSH…' : 'Abriendo la terminal local…';
    $('terminal-local').disabled = true;
    try {
      const created = await api('/terminals', {target, size:size()});
      if (view !== openVersion) {
        await api('/terminals/' + created.id, undefined, 'DELETE').catch(() => {});
        return;
      }
      entries.set(created.id, created);
      if (!section.hidden) activate(created);
    } catch (error) {
      if (view === openVersion) status.textContent = error.message;
    } finally {
      if (view === openVersion) $('terminal-local').disabled = false;
    }
  }

  $('terminal-local').onclick = () => void start({kind:'local', directory:directory.value.trim() || null});
  $('terminal-interrupt').onclick = () => { send('\x03'); term?.focus(); };
  $('terminal-tab-key').onclick = () => { send('\t'); term?.focus(); };
  $('terminal-close').onclick = async () => {
    const entry = active;
    if (!entry) return;
    tabVersion++;
    $('terminal-close').disabled = true;
    try {
      await api('/terminals/' + entry.id, undefined, 'DELETE');
      entries.delete(entry.id);
      if (active === entry) {
        polling?.abort();
        active = undefined;
        if (entries.size) activate(entries.values().next().value);
        else {
          term.reset();
          term.clear();
          status.textContent = 'Terminal cerrada.';
        }
      }
    } catch (error) {
      if (active === entry) status.textContent = error.message;
    } finally { renderTabs(); }
  };

  async function ssh(session, showWorkspace, stillCurrent) {
    if (openingSsh) return;
    openingSsh = true;
    try {
      const target = await api('/sessions/' + session + '/server');
      if (!stillCurrent()) return;
      if (!target) throw new Error('El chat ya no está vinculado a un servidor.');
      showWorkspace();
      sshTarget = {session, revision:target.revision};
      const host = target.host.includes(':') ? '[' + target.host + ']' : target.host;
      $('terminal-ssh-name').textContent = target.name + ' · ' + target.username + '@' + host + ':' + target.port +
        (target.via ? ' · vía ' + target.via : '');
      sshPassword.value = '';
      sshPassword.disabled = Boolean(target.via);
      $('terminal-ssh-password-label').hidden = sshPassword.disabled;
      dialog.showModal();
    } finally { openingSsh = false; }
  }

  $('terminal-ssh-cancel').onclick = () => dialog.close();
  dialog.addEventListener('close', () => { sshPassword.value = ''; sshTarget = undefined; });
  $('terminal-ssh-form').onsubmit = event => {
    event.preventDefault();
    if (!sshTarget) return;
    const target = {kind:'ssh', ...sshTarget, password:sshPassword.value || null};
    sshTarget = undefined;
    sshPassword.value = '';
    dialog.close();
    void start(target);
  };

  async function git(view) {
    const revision = ++gitVersion;
    $('workbench-git-status').textContent = 'Consultando Git…';
    $('workbench-git-output').hidden = true;
    try {
      const result = await api('/workbench/git', {view,directory:directory.value.trim() || null});
      if (revision !== gitVersion) return;
      $('workbench-git-status').textContent = result.directory + (result.truncated ? ' · Salida recortada' : '');
      $('workbench-git-output').textContent = result.text || 'Sin cambios para mostrar.';
      $('workbench-git-output').hidden = false;
    } catch (error) {
      if (revision === gitVersion) $('workbench-git-status').textContent = error.message;
    }
  }

  for (const button of document.querySelectorAll('[data-workbench-git]')) {
    button.onclick = () => void git(button.dataset.workbenchGit);
  }

  function reset() {
    improvements.reset();
    openVersion++;
    tabVersion++;
    gitVersion++;
    if (dialog.open) dialog.close();
    sshPassword.value = '';
    hide();
    active = undefined;
    entries.clear();
    status.textContent = '';
    editor.reset();
    remoteVersion++;
    worktreeVersion++;
    worktree.disabled = false;
    editorScope = undefined;
    directoryStatus.hidden = true;
    remoteTarget = undefined;
    remotePassword.value = '';
    remotePath.value = '';
    if (remoteDialog.open) remoteDialog.close();
    closeRemote.hidden = true;
    gitActions.reset();
    directory.value = '';
    $('workbench-git-status').textContent = '';
    $('workbench-git-output').textContent = '';
    $('workbench-git-output').hidden = true;
    $('terminal-local').disabled = false;
    term?.reset();
    term?.clear();
    renderTabs();
  }

  return {show, hide, reset, ssh, remoteWorkspace, canLeave:editor.canLeave};
}
