const $ = id => document.getElementById(id);
const names = {decision:'Decisión',fact:'Hecho',bug:'Incidencia',preference:'Preferencia',handoff:'Traspaso'};

export function setupMemory(api, openSource) {
  const panel = $('project-memory');
  const form = $('memory-form');
  const searchForm = $('memory-search');
  const status = $('memory-status');
  const save = $('memory-save');
  let project;
  let observation;
  let generation = 0;
  let searchVersion = 0;
  let editorVersion = 0;
  let previewRevision = -1;
  let revision = 0;

  const base = () => '/projects/' + project + '/memory';
  const value = id => $(id).value;
  const show = message => { status.textContent = message ?? ''; };
  const fields = () => ({
    kind:value('memory-kind'),title:value('memory-title'),content:value('memory-content'),
    tags:value('memory-tags').split(',').map(tag => tag.trim()).filter(Boolean)
  });

  function clearPreview() {
    revision++;
    previewRevision = -1;
    save.disabled = true;
    $('memory-preview-output').hidden = true;
  }

  function closeEditor() {
    editorVersion++;
    observation = undefined;
    form.reset();
    form.hidden = true;
    clearPreview();
  }

  function attach(id) {
    generation++;
    project = id;
    panel.open = false;
    searchForm.reset();
    $('memory-results').replaceChildren();
    show('');
    closeEditor();
  }

  function begin(item) {
    editorVersion++;
    observation = item?.id;
    form.reset();
    $('memory-kind').value = item?.kind ?? 'fact';
    $('memory-title').value = item?.title ?? '';
    $('memory-content').value = item?.content ?? '';
    $('memory-tags').value = item?.tags.join(', ') ?? '';
    const source = item?.source;
    $('memory-source').hidden = !source;
    $('memory-source').onclick = source ? () => openSource(source) : null;
    for (const field of ['memory-kind','memory-title','memory-content','memory-tags']) {
      $(field).disabled = !!source;
    }
    $('memory-preview').hidden = save.hidden = !!source;
    $('memory-delete').hidden = !observation || !!source;
    form.hidden = false;
    clearPreview();
    $(source ? 'memory-source' : 'memory-title').focus();
  }

  async function refresh() {
    const view = generation;
    const request = ++searchVersion;
    if (!project || !panel.open) return;
    try {
      const hits = await api(base() + '?q=' + encodeURIComponent(value('memory-query')));
      if (view !== generation || request !== searchVersion) return;
      $('memory-results').replaceChildren(...hits.map(hit => {
        const li = document.createElement('li');
        const button = document.createElement('button');
        const excerpt = document.createElement('p');
        button.textContent = hit.title;
        button.type = 'button';
        button.onclick = async () => {
          const editor = ++editorVersion;
          try {
            const item = await api(base() + '/' + hit.id);
            if (view === generation && editor === editorVersion) begin(item);
          } catch (error) { if (view === generation) show(error.message); }
        };
        excerpt.textContent = names[hit.kind] + ' · ' + hit.excerpt;
        li.append(button,excerpt);
        return li;
      }));
      if (!hits.length) {
        const row = document.createElement('li');
        row.textContent = value('memory-query') ? 'Sin coincidencias en este proyecto.' : 'Todavía no hay observaciones.';
        $('memory-results').append(row);
      }
    } catch (error) { if (view === generation && request === searchVersion) show(error.message); }
  }

  panel.ontoggle = () => { if (panel.open) void refresh(); };
  searchForm.onsubmit = event => { event.preventDefault(); show(''); void refresh(); };
  form.oninput = clearPreview;
  $('memory-new').onclick = () => { show(''); begin(); };
  $('memory-cancel').onclick = closeEditor;

  $('memory-preview').onclick = async () => {
    if (!form.reportValidity()) return;
    const view = generation;
    const editor = editorVersion;
    const current = revision;
    try {
      const result = await api(base() + '/preview', fields());
      if (view !== generation || editor !== editorVersion || current !== revision) return;
      const detail = [result.title,result.content,result.tags.join(', ')].filter(Boolean).join('\n\n');
      $('memory-preview-output').textContent = detail;
      $('memory-preview-output').hidden = false;
      show(result.redactions ? 'Redacciones aplicadas: ' + result.redactions : 'Previsualización lista para guardar.');
      previewRevision = revision;
      save.disabled = false;
    } catch (error) { if (view === generation && editor === editorVersion) show(error.message); }
  };

  async function change(operation,message) {
    const view = generation;
    const editor = editorVersion;
    save.disabled = true;
    $('memory-delete').disabled = true;
    try {
      await operation();
      if (view !== generation || editor !== editorVersion) return;
      closeEditor();
      show(message);
      await refresh();
    } catch (error) {
      if (view === generation && editor === editorVersion) {
        show(error.message);
        save.disabled = previewRevision !== revision;
      }
    } finally { $('memory-delete').disabled = false; }
  }

  form.onsubmit = event => {
    event.preventDefault();
    if (previewRevision !== revision) return;
    const path = observation ? base() + '/' + observation : base();
    const input = fields();
    void change(() => api(path,input), 'Observación guardada.');
  };
  $('memory-delete').onclick = () => {
    if (!observation || !window.confirm('¿Eliminar esta observación de la memoria del proyecto?')) return;
    const path = base() + '/' + observation;
    void change(() => api(path,undefined,'DELETE'),'Observación eliminada.');
  };

  return {attach};
}
