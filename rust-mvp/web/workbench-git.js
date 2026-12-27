const $ = id => document.getElementById(id);

export function setupGitActions(api, directory, refreshStatus) {
  const files = $('git-action-files');
  const status = $('git-action-status');
  const dialog = $('git-commit-dialog');
  const message = $('git-commit-message');
  const dialogStatus = $('git-commit-status');
  const submit = $('git-commit-submit');
  const cancel = $('git-commit-cancel');
  const loadButton = $('git-load-files');
  const reviewButton = $('git-review');
  let request = 0;
  let pending = false;
  let reviewed;

  function sync() {
    for (const button of [loadButton, reviewButton, ...files.querySelectorAll('button')]) {
      button.disabled = pending;
    }
    submit.disabled = pending || !reviewed;
    cancel.disabled = pending;
  }

  async function run(path, task, report = status) {
    if (pending) return;
    if (!path) {
      report.textContent = 'Ingresá la ruta absoluta del repositorio local.';
      directory.focus();
      return;
    }
    const ticket = ++request;
    pending = true;
    sync();
    report.textContent = 'Consultando Git…';
    try {
      await task(() => ticket === request);
    } catch (error) {
      if (ticket === request) report.textContent = error.message;
    } finally {
      if (ticket === request) {
        pending = false;
        sync();
      }
    }
  }

  function render(changes, path) {
    if (directory.value.trim() !== path) return;
    files.replaceChildren(...changes.map(change => {
      const row = document.createElement('li');
      const name = document.createElement('span');
      name.textContent = change.path;
      row.append(name);
      if (change.conflicted) {
        row.append(' · En conflicto');
        return row;
      }
      if (change.staged) row.append(' · Preparado');
      if (change.unstaged) row.append(' · Con cambios sin preparar');
      for (const [visible, action, label] of [
        [change.unstaged, 'stage', 'Preparar'],
        [change.staged, 'unstage', 'Quitar del commit'],
      ]) {
        if (!visible) continue;
        const button = document.createElement('button');
        button.type = 'button';
        button.className = 'secondary';
        button.textContent = label;
        button.setAttribute('aria-label', label + ' ' + change.path);
        button.onclick = () => {
          if (directory.value.trim() !== path) return;
          void run(path, async current => {
            const result = await api('/workbench/git/index', {
              directory:path, path:change.path, action,
            });
            if (current()) render(result, path);
          });
        };
        row.append(button);
      }
      return row;
    }));
    status.textContent = changes.length ? '' : 'No hay cambios de archivos para mostrar.';
  }

  function list() {
    const path = directory.value.trim();
    return run(path, async current => {
      const changes = await api('/workbench/git/changes', {directory:path});
      if (current()) render(changes, path);
    });
  }

  loadButton.onclick = () => void list();
  reviewButton.onclick = () => {
    const path = directory.value.trim();
    void run(path, async current => {
      const result = await api('/workbench/git/review', {directory:path});
      if (!current() || directory.value.trim() !== path) return;
      reviewed = {directory:path, revision:result.revision};
      $('git-commit-directory').textContent = path;
      $('git-commit-summary').textContent = result.summary;
      $('git-commit-diff').textContent = result.diff;
      dialogStatus.textContent = '';
      status.textContent = '';
      dialog.showModal();
      message.focus();
    });
  };

  $('git-commit-form').onsubmit = event => {
    event.preventDefault();
    if (pending || !reviewed) return;
    const input = {...reviewed, message:message.value};
    void run(input.directory, async current => {
      await api('/workbench/git/commit', input);
      if (!current()) return;
      reviewed = undefined;
      message.value = '';
      dialog.close();
      files.replaceChildren();
      status.textContent = 'Commit local creado.';
      refreshStatus();
    }, dialogStatus);
  };
  cancel.onclick = () => dialog.close();
  dialog.addEventListener('cancel', event => { if (pending) event.preventDefault(); });
  dialog.addEventListener('close', () => { reviewed = undefined; sync(); });
  directory.addEventListener('input', () => {
    request++;
    pending = false;
    files.replaceChildren();
    status.textContent = '';
    sync();
  });

  return {
    reset() {
      request++;
      pending = false;
      reviewed = undefined;
      message.value = '';
      if (dialog.open) dialog.close();
      files.replaceChildren();
      status.textContent = '';
      sync();
    },
  };
}
