const $ = id => document.getElementById(id);

export function setupSummary(api) {
  const panel = $('chat-summary');
  const form = $('summary-form');
  const fields = $('summary-fields');
  const project = $('summary-project');
  const title = $('summary-title');
  const content = $('summary-content');
  const preview = $('summary-preview-output');
  const save = $('summary-save');
  const remove = $('summary-remove');
  let session;
  let boundProject;
  let generation = 0;
  let revision = 0;
  let approvedPreview = -1;
  let loaded = false;

  const path = () => '/sessions/' + session + '/summary';
  const status = message => { $('summary-status').textContent = message; };
  const input = () => ({project:project.value,title:title.value,content:content.value});

  function invalidatePreview() {
    revision++;
    approvedPreview = -1;
    save.disabled = true;
    preview.hidden = true;
    preview.textContent = '';
  }

  function display(item) {
    project.value = boundProject ?? item?.project ?? '';
    title.value = item?.title ?? '';
    content.value = item?.content ?? '';
    remove.hidden = !item;
    invalidatePreview();
  }

  function attach(id, projectId) {
    generation++;
    session = id;
    boundProject = projectId;
    project.disabled = Boolean(boundProject);
    loaded = false;
    panel.open = false;
    panel.hidden = !id;
    form.hidden = true;
    fields.disabled = false;
    display(null);
    status('');
  }

  panel.ontoggle = async () => {
    if (!panel.open || !session || loaded) return;
    const view = ++generation;
    status('Cargando proyectos…');
    try {
      const [projects, item] = await Promise.all([api('/projects'), api(path())]);
      if (view !== generation) return;
      project.replaceChildren(new Option('Elegí un proyecto', '', true, true),
        ...projects.map(item => new Option(item.title,item.id)));
      project.options[0].disabled = true;
      loaded = projects.length > 0;
      form.hidden = !loaded;
      display(item);
      status(loaded ? '' : 'Creá un proyecto para guardar el resumen.');
    } catch (error) { if (view === generation) status(error.message); }
  };

  form.oninput = invalidatePreview;
  $('summary-preview').onclick = async () => {
    if (!form.reportValidity()) return;
    const view = generation;
    const current = revision;
    try {
      const result = await api(path() + '/preview', input());
      if (view !== generation || current !== revision) return;
      preview.textContent = [result.title,result.content].join('\n\n');
      preview.hidden = false;
      status(result.redactions ? 'Se ocultaron credenciales o secretos detectados.' : 'Vista previa lista para guardar.');
      approvedPreview = revision;
      save.disabled = false;
    } catch (error) { if (view === generation && current === revision) status(error.message); }
  };

  async function update(operation, message) {
    const view = generation;
    fields.disabled = true;
    try {
      const result = await operation();
      if (view !== generation) return;
      display(result);
      status(message);
    } catch (error) { if (view === generation) status(error.message); }
    finally { if (view === generation) fields.disabled = false; }
  }

  form.onsubmit = event => {
    event.preventDefault();
    if (approvedPreview !== revision || fields.disabled) return;
    const data = input();
    void update(() => api(path(),data), 'Resumen guardado en la memoria del proyecto.');
  };
  remove.onclick = () => {
    if (!window.confirm('¿Eliminar el resumen de la memoria del proyecto?')) return;
    void update(async () => { await api(path(),undefined,'DELETE'); }, 'Resumen eliminado.');
  };

  return {attach};
}
