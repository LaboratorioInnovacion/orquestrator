const $ = id => document.getElementById(id);

export function setupWorkspaceAssistant({context, openFile, applied}) {
  const search = $('workspace-assistant-search');
  const query = $('workspace-assistant-query');
  const results = $('workspace-assistant-results');
  const searchStatus = $('workspace-assistant-search-status');
  const open = $('workspace-assistant-open');
  const dialog = $('workspace-assistant-dialog');
  const form = $('workspace-assistant-form');
  const instruction = $('workspace-assistant-instruction');
  const extra = $('workspace-assistant-context');
  const status = $('workspace-assistant-status');
  const review = $('workspace-assistant-review');
  const apply = $('workspace-assistant-apply');
  const close = $('workspace-assistant-close');
  let selected;
  let proposal;
  let applying = false;
  let busy = false;
  let view = 0;
  let searchView = 0;

  const stillSelected = () => {
    const active = context();
    return active && active.request === selected?.request &&
      active.file === selected?.file && !active.dirty;
  };

  function sync() {
    const active = context();
    search.hidden = !active?.remote;
    open.hidden = !active;
    open.disabled = !active?.file?.writable || active.dirty;
    open.title = active?.dirty ? 'Guardá el borrador antes de solicitar una propuesta.' : '';
  }

  search.onsubmit = async event => {
    event.preventDefault();
    const active = context();
    const literal = query.value.trim();
    if (!active || !literal) return;
    const ticket = ++searchView;
    results.replaceChildren();
    searchStatus.textContent = 'Buscando…';
    try {
      const found = await active.request('/workbench/search', {directory:active.directory, query:literal});
      if (ticket !== searchView) return;
      searchStatus.textContent = found.matches.length
        ? (found.truncated ? 'Se alcanzó el límite de búsqueda.' : '')
        : 'Sin coincidencias en los archivos revisados.';
      for (const hit of found.matches) {
        const item = document.createElement('li');
        const button = document.createElement('button');
        button.type = 'button';
        button.className = 'secondary';
        button.textContent = hit.path + ':' + hit.line;
        button.onclick = () => openFile(hit.path);
        const excerpt = document.createElement('small');
        excerpt.textContent = hit.text;
        item.append(button, excerpt);
        results.append(item);
      }
    } catch (error) {
      if (ticket === searchView) searchStatus.textContent = error.message;
    }
  };

  open.onclick = () => {
    selected = context();
    if (!selected?.file || selected.dirty) return;
    view++;
    proposal = undefined;
    busy = false;
    form.hidden = false;
    form.reset();
    extra.value = '';
    $('workspace-assistant-context-label').hidden = !selected.remote;
    extra.hidden = !selected.remote;
    $('workspace-assistant-disclosure').textContent = selected.remote
      ? 'Codex recibe el archivo seleccionado y las coincidencias de la búsqueda adicional.'
      : 'Codex recibe el archivo seleccionado.';
    apply.textContent = selected.remote ? 'Aprobar y aplicar al VPS' : 'Aprobar y aplicar';
    review.hidden = true;
    status.textContent = '';
    $('workspace-assistant-path').textContent = selected.directory + '/' + selected.file.path;
    $('workspace-assistant-generate').disabled = false;
    dialog.showModal();
    instruction.focus();
  };

  form.onsubmit = async event => {
    event.preventDefault();
    if (busy || !stillSelected()) return;
    const ticket = ++view;
    const target = selected;
    busy = true;
    status.textContent = 'Esperando la propuesta de Codex…';
    $('workspace-assistant-generate').disabled = true;
    try {
      const next = await target.request('/workbench/proposals', {
        directory:target.directory, path:target.file.path, expected:target.file.revision,
        instruction:instruction.value, search:extra.value.trim() || null,
      });
      if (ticket !== view || !dialog.open || !stillSelected()) {
        void target.request('/workbench/discard-proposal', {id:next.id}).catch(() => {});
        return;
      }
      proposal = next;
      $('workspace-assistant-summary').textContent = next.summary;
      $('workspace-assistant-before').textContent = next.before;
      $('workspace-assistant-after').textContent = next.after;
      status.textContent = 'Compará las dos versiones antes de aprobar.';
      form.hidden = true;
      review.hidden = false;
      apply.disabled = false;
    } catch (error) {
      if (ticket === view) status.textContent = error.message;
    } finally {
      if (ticket === view) {
        busy = false;
        $('workspace-assistant-generate').disabled = false;
      }
    }
  };

  apply.onclick = async () => {
    if (!proposal || applying || !stillSelected()) return;
    apply.disabled = true;
    close.disabled = true;
    applying = true;
    status.textContent = 'Aplicando cambios…';
    try {
      await selected.request('/workbench/apply-proposal', {id:proposal.id});
      await applied(selected.file.path);
      status.textContent = selected.remote ? 'Propuesta aplicada al VPS.' : 'Propuesta aplicada al archivo local.';
    } catch (error) {
      status.textContent = error.message + ' Abrí una revisión nueva para volver a intentar.';
    } finally {
      proposal = undefined;
      applying = false;
      close.disabled = false;
    }
  };
  close.onclick = () => { if (!applying) dialog.close(); };
  dialog.addEventListener('cancel', event => { if (applying) event.preventDefault(); });
  dialog.addEventListener('close', () => {
    if (selected && proposal) {
      void selected.request('/workbench/discard-proposal', {id:proposal.id}).catch(() => {});
    }
    view++;
    selected = undefined;
    proposal = undefined;
    $('workspace-assistant-before').textContent = '';
    $('workspace-assistant-after').textContent = '';
  });

  return {
    sync,
    reset() {
      view++;
      searchView++;
      if (dialog.open) dialog.close();
      selected = undefined;
      proposal = undefined;
      query.value = '';
      results.replaceChildren();
      searchStatus.textContent = '';
    },
  };
}
