import {setupWorkspaceAssistant} from './workbench-assistant.js';

const $ = id => document.getElementById(id);

export function setupEditor(api) {
  const section = $('workbench-editor');
  const tree = $('workbench-tree');
  const text = $('workbench-file-text');
  const saveButton = $('workbench-file-save');
  const reloadButton = $('workbench-file-reload');
  const message = $('workbench-file-status');
  const diff = $('workbench-file-diff');
  let root;
  let request = api;
  let current;
  let view = 0;
  let diffView = 0;
  let saving = false;
  let opening = false;
  let remote = false;
  const assistant = setupWorkspaceAssistant({
    context: () => root ? {directory:root, file:current, request, remote, dirty:dirty()} : undefined,
    openFile: path => void loadFile(path),
    applied: async path => { if (current?.path === path) await loadFile(path, {reload:true}); },
  });

  const dirty = () => Boolean(current && text.value !== current.text);
  const canLeave = () => !saving && (!dirty() || window.confirm('Hay cambios sin guardar. ¿Querés descartarlos?'));

  function sync() {
    const editing = Boolean(current);
    assistant.sync();
    $('workbench-file-actions').hidden = !editing;
    $('workbench-file-pane').hidden = !editing;
    text.readOnly = opening || (editing && !current.writable);
    saveButton.disabled = opening || saving || !editing || !current.writable || !dirty();
    reloadButton.disabled = opening || saving || !editing;
    $('workbench-file-dirty').textContent = dirty() ? 'Sin guardar' : '';
  }

  function clearFile() {
    current = undefined;
    text.value = '';
    $('workbench-file-name').textContent = 'Elegí un archivo';
    tree.querySelector('[aria-current="true"]')?.removeAttribute('aria-current');
    diff.hidden = true;
    diff.textContent = '';
    diffView++;
    message.textContent = '';
    sync();
  }

  async function loadFile(path, {reload = false} = {}) {
    if (!root || saving || (!reload && current?.path === path)) return;
    if (!canLeave()) return;
    const directory = root;
    const generation = ++view;
    opening = true;
    sync();
    message.textContent = 'Abriendo archivo…';
    try {
      const document = await request('/workbench/file', {directory,path});
      if (generation !== view) return;
      clearFile();
      current = {...document,path};
      text.value = document.text;
      $('workbench-file-name').textContent = path;
      for (const button of tree.querySelectorAll('button[data-file]')) {
        if (button.dataset.file === path) button.setAttribute('aria-current', 'true');
      }
      message.textContent = document.writable
        ? document.newline === 'mixed' ? 'Finales de línea mezclados. Si guardás cambios, se usarán saltos LF.' : ''
        : 'Archivo de solo lectura.';
      sync();
      text.focus();
    } catch (error) {
      if (generation === view) message.textContent = error.message;
    } finally {
      if (generation === view) { opening = false; sync(); }
    }
  }

  async function listInto(target, path, directory, ticket) {
    target.textContent = 'Cargando…';
    try {
      const result = await request('/workbench/files', {directory,path});
      if (!target.isConnected || root !== directory || ticket !== treeRevision) return;
      const rows = result.entries.map(({name, directory: folder}) => {
        const child = path ? path + '/' + name : name;
        const item = document.createElement('li');
        if (folder) {
          const details = document.createElement('details');
          const summary = document.createElement('summary');
          const children = document.createElement('ul');
          summary.textContent = name;
          details.append(summary, children);
          details.addEventListener('toggle', () => {
            if (details.open && !children.childNodes.length) {
              void listInto(children, child, directory, ticket);
            }
          });
          item.append(details);
        } else {
          const button = document.createElement('button');
          button.type = 'button';
          button.className = 'secondary file-tree-entry';
          button.textContent = name;
          button.dataset.file = child;
          button.title = child;
          button.onclick = () => void loadFile(child);
          if (current?.path === child) button.setAttribute('aria-current','true');
          item.append(button);
        }
        return item;
      });
      if (result.truncated || !rows.length) {
        const message = document.createElement('li');
        message.className = 'file-tree-note';
        message.textContent = result.truncated ? 'Se muestran hasta ' + (result.limit || 500) + ' entradas.' : 'Carpeta vacía.';
        rows.push(message);
      }
      target.replaceChildren(...rows);
    } catch (error) {
      if (root === directory && ticket === treeRevision) {
        target.textContent = error.message;
      }
    }
  }

  let treeRevision = 0;
  function openRoot(folder, transport = api, label = folder, ssh = false) {
    if (!canLeave()) return false;
    view++;
    opening = false;
    const ticket = ++treeRevision;
    root = folder;
    assistant.reset();
    remote = ssh;
    request = ssh ? transport : (route, body, method) => {
      if (route === '/workbench/proposals') {
        const {search, ...input} = body;
        void search;
        return transport(route, input);
      }
      if (route === '/workbench/apply-proposal' || route === '/workbench/discard-proposal') {
        const proposal = '/workbench/proposals/' + encodeURIComponent(body.id);
        return route === '/workbench/apply-proposal'
          ? transport(proposal + '/apply', {})
          : transport(proposal, undefined, 'DELETE');
      }
      return transport(route, body, method);
    };
    $('workbench-root').textContent = label;
    clearFile();
    section.hidden = false;
    void listInto(tree, '', root, ticket);
    return true;
  }

  async function save() {
    if (opening || saving || !current || !current.writable || !dirty()) return;
    const file = current;
    const draft = text.value;
    saving = true;
    sync();
    message.textContent = 'Guardando…';
    try {
      const saved = await request('/workbench/file', {
        directory:root, path:file.path, revision:file.revision, text:draft,
      }, 'PUT');
      if (current !== file) return;
      current = {...saved,path:file.path};
      if (text.value === draft) text.value = saved.text;
      message.textContent = 'Guardado.';
      if (!diff.hidden) void showDiff(diff.dataset.view);
    } catch (error) {
      if (current === file) message.textContent = error.message;
    } finally {
      saving = false;
      sync();
    }
  }

  async function showDiff(mode) {
    if (!current) return;
    const file = current;
    const ticket = ++diffView;
    diff.dataset.view = mode;
    diff.textContent = 'Consultando Git…';
    diff.hidden = false;
    try {
      const result = await request('/workbench/git', {directory:root, file:file.path, view:mode});
      if (ticket !== diffView || current !== file) return;
      diff.textContent = (result.truncated ? 'Salida recortada.\n\n' : '') +
        (result.text || 'Sin cambios registrados por Git en esta vista. Los archivos nuevos aparecen en el estado de Git.');
    } catch (error) {
      if (ticket === diffView && current === file) diff.textContent = error.message;
    }
  }

  text.addEventListener('input', sync);
  text.addEventListener('keydown', event => {
    if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 's') {
      event.preventDefault();
      void save();
    }
  });
  window.addEventListener('beforeunload', event => {
    if (dirty()) { event.preventDefault(); event.returnValue = ''; }
  });
  saveButton.onclick = () => void save();
  reloadButton.onclick = () => { if (current) void loadFile(current.path,{reload:true}); };
  $('workbench-file-changes').onclick = () => void showDiff('diff');
  $('workbench-file-staged').onclick = () => void showDiff('staged');

  return {
    canLeave, openRoot, hasDraft: () => saving || dirty(),
    reset() {
      view++;
      treeRevision++;
      root = undefined;
      request = api;
      assistant.reset();
      remote = false;
      saving = false;
      opening = false;
      clearFile();
      tree.replaceChildren();
      $('workbench-root').textContent = '';
      section.hidden = true;
    },
  };
}
