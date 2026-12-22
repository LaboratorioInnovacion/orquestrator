import {setupMemory} from './memory.js';

const $ = id => document.getElementById(id);
const labels = {
  queued: 'En cola', waiting: 'Espera dependencias', running: 'En ejecución', review: 'Pendiente de revisión',
  approved: 'Aprobada', failed: 'Falló', cancelled: 'Cancelada', interrupted: 'Interrumpida', completed: 'Completada'
};
const roles = {researcher:'Investigador',executor:'Ejecutor',reviewer:'Revisor'};

function element(tag, text) {
  const node = document.createElement(tag);
  if (text !== undefined) node.textContent = text;
  return node;
}

function button(text, action, secondary = false) {
  const node = element('button', text);
  node.type = 'button';
  if (secondary) node.className = 'secondary';
  node.addEventListener('click', action);
  return node;
}

function field(card, fieldName, labelText, initial, options) {
  const label = element('label', labelText);
  const input = element(options ? 'select' : fieldName === 'instruction' ? 'textarea' : 'input');
  input.name = fieldName;
  input.required = fieldName !== 'dependencies';
  if (options) input.replaceChildren(...Object.entries(options).map(([value,text]) => new Option(text,value)));
  input.value = initial ?? '';
  label.append(input);
  card.append(label);
}

function taskFields(task = {}) {
  const card = element('fieldset');
  card.className = 'task-fields';
  card.append(element('legend','Tarea'));
  field(card,'key','Clave',task.key);
  field(card,'role','Perfil',task.role ?? 'executor',roles);
  field(card,'instruction','Instrucción',task.instruction);
  field(card,'dependencies','Dependencias (claves separadas por comas)',task.depends_on?.join(', '));
  card.append(button('Quitar tarea', () => {
    if ($('task-fields').children.length > 1) card.remove();
  }, true));
  $('task-fields').append(card);
}

export function setupProjects({api,note,openSource}) {
  const memory = setupMemory(api, openSource);
  let project;
  let draft;
  let draftState;
  let generation = 0;
  let timer;
  let signature;
  let snapshotRequest = 0;

  function hide() {
    generation++;
    clearTimeout(timer);
    $('project-workspace').hidden = true;
    memory.attach(undefined);
  }

  function reset() {
    hide();
    project = undefined;
    draft = undefined;
    signature = undefined;
    $('plan-form').reset();
    $('project-list').replaceChildren();
    $('draft-list').replaceChildren();
    $('project-tasks').replaceChildren();
  }

  function showForm() {
    generation++;
    clearTimeout(timer);
    project = undefined;
    draft = undefined;
    showDraftState(undefined);
    $('plan-form').hidden = false;
    $('project-view').hidden = true;
    $('plan-form').reset();
    $('task-fields').replaceChildren();
    taskFields();
    $('project-title').focus();
  }

  async function list() {
    const view = generation;
    const [items, drafts] = await Promise.all([api('/projects'),api('/plan-drafts')]);
    if (generation !== view) return;
    $('project-list').replaceChildren(...items.map(item => {
      const li = element('li');
      const select = button(item.title, () => void open(item.id).catch(error => note(error.message)));
      select.dataset.project = item.id;
      if (item.id === project) select.setAttribute('aria-current','true');
      li.append(select);
      return li;
    }));
    $('draft-list-group').hidden = !drafts.length;
    $('draft-list').replaceChildren(...drafts.map(item => {
      const li = element('li');
      const select = button(item.title, () => void openDraft(item.id).catch(error => note(error.message)), true);
      select.dataset.draft = item.id;
      if (item.id === draft) select.setAttribute('aria-current','true');
      li.append(select);
      return li;
    }));
    return {items,drafts};
  }

  async function show() {
    $('project-workspace').hidden = false;
    const lists = await list();
    if (!lists) return;
    if (draft) await openDraft(draft);
    else if (project || lists.items.length) await open(project ?? lists.items[0].id);
    else if (lists.drafts.length) await openDraft(lists.drafts[0].id);
    else showForm();
  }

  async function open(id) {
    generation++;
    signature = undefined;
    clearTimeout(timer);
    project = id;
    memory.attach(id);
    draft = undefined;
    draftState = undefined;
    $('plan-form').hidden = true;
    $('project-view').hidden = false;
    $('project-tasks').replaceChildren();
    for (const button of $('project-list').querySelectorAll('button')) {
      if (button.dataset.project === project) button.setAttribute('aria-current','true');
      else button.removeAttribute('aria-current');
    }
    await refresh(generation);
  }

  function showDraftState(state, message) {
    draftState = state;
    const waiting = state === 'running';
    const canEdit = !state || state === 'completed';
    $('generate-draft').disabled = waiting;
    $('cancel-draft').hidden = !waiting;
    $('project-title').readOnly = waiting;
    $('objective').readOnly = waiting;
    $('task-fields').hidden = !canEdit;
    $('add-task').hidden = !canEdit;
    $('example-plan').hidden = !!state;
    $('plan-form').querySelector('button[type=submit]').disabled = !canEdit;
    $('draft-status').hidden = !message;
    $('draft-status').textContent = message ?? '';
  }

  async function openDraft(id) {
    const view = ++generation;
    clearTimeout(timer);
    project = undefined;
    draft = id;
    for (const button of $('draft-list').querySelectorAll('button')) {
      if (button.dataset.draft === draft) button.setAttribute('aria-current','true');
      else button.removeAttribute('aria-current');
    }
    $('project-view').hidden = true;
    $('plan-form').hidden = false;
    showDraftState('running', 'Cargando borrador…');
    try { await readDraft(view, true); }
    catch (error) {
      if (view === generation) showDraftState('failed','No se pudo cargar el borrador. Volvé a abrirlo desde la lista.');
      throw error;
    }
  }

  async function readDraft(view, fillHeader = false) {
    if (view !== generation || !draft) return;
    const data = await api('/plan-drafts/' + draft);
    if (view !== generation) return;
    if (data.project) {
      await open(data.project);
      await list();
      return;
    }
    if (fillHeader) {
      $('project-title').value = data.title;
      $('objective').value = data.objective;
    }
    if (data.state === 'running') {
      showDraftState('running','El coordinador está preparando un borrador.');
      timer = setTimeout(() => void readDraft(view).catch(error => {
        if (view === generation) {
          showDraftState('failed','No se pudo actualizar el borrador. Volvé a abrirlo desde la lista.');
          note(error.message);
        }
      }), 700);
    } else if (data.state === 'completed') {
      $('task-fields').replaceChildren();
      for (const task of data.plan.tasks) taskFields(task);
      showDraftState('completed','Borrador listo. Revisá las tareas antes de guardar el plan.');
    } else {
      showDraftState(data.state, data.error ?? 'La generación se interrumpió. Podés solicitar otra.');
    }
  }

  async function refresh(view) {
    if (!project || view !== generation) return;
    clearTimeout(timer);
    const request = ++snapshotRequest;
    const data = await api('/projects/' + project);
    if (view !== generation || request !== snapshotRequest) return;
    const next = JSON.stringify(data);
    if (signature !== next) {
      signature = next;
      render(data, view);
    }
    if (data.tasks.some(task => task.state === 'running' || (task.state === 'queued' && data.project.active))) {
      timer = setTimeout(() => void refresh(view).catch(error => note(error.message)), 550);
    }
  }

  async function action(view, operation) {
    try {
      await operation();
      if (view === generation) {
        note('');
        await refresh(view);
      }
    } catch (error) {
      if (view === generation) note(error.message);
    }
  }

  function render(data, view) {
    const {project: current, tasks} = data;
    $('project-heading').textContent = current.title;
    $('project-objective').textContent = current.objective;
    const toggle = $('project-toggle');
    const done = tasks.every(task => task.state === 'approved');
    toggle.hidden = done;
    toggle.textContent = current.active ? 'Pausar plan' : 'Activar plan';
    toggle.onclick = () => void action(view, () => api('/projects/' + current.id + '/active', {active:!current.active}));
    const openAttempts = new Set([...$('project-tasks').querySelectorAll('details[open]')].map(detail => detail.dataset.run));
    $('project-tasks').replaceChildren(...tasks.map(task => taskCard(current.id, task, view, openAttempts)));
  }

  function taskCard(id, task, view, openAttempts) {
    const card = element('article');
    card.className = 'project-task';
    const heading = element('div');
    heading.className = 'task-heading';
    const badge = element('span',labels[task.state] ?? task.state);
    badge.className = 'state-tag';
    badge.dataset.state = task.state;
    heading.append(element('h2',task.key),badge);
    card.append(heading,element('p',roles[task.role] + ' · ' + task.instruction));
    if (task.depends_on.length) card.append(element('p','Depende de ' + task.depends_on.join(', ')));
    for (const [index,run] of task.runs.entries()) {
      const detail = element('details');
      detail.dataset.run = run.id;
      const output = element('pre');
      const profile = element('p');
      profile.hidden = true;
      detail.append(element('summary',`Intento ${index+1} · ${labels[run.state] ?? run.state}`),output,profile);
      if (run.note) detail.append(element('p','Nota de revisión: ' + run.note));
      let loaded = false;
      detail.ontoggle = async () => {
        if (!detail.open || loaded) return;
        loaded = true;
        try {
          const [result, snapshot] = await Promise.all([api('/runs/' + run.id),api('/runs/' + run.id + '/profile')]);
          if (snapshot) {
            profile.hidden = false;
            profile.textContent = `Perfil: ${snapshot.name} ${snapshot.version} · Observaciones consultadas: ${snapshot.memory_ids.length}`;
          }
          output.textContent = [result.answer, result.error].filter(Boolean).join('\n\n') || 'Todavía sin entrega.';
        } catch (error) {
          loaded = false;
          output.textContent = error.message;
        }
      };
      detail.open = openAttempts.has(run.id);
      card.append(detail);
    }
    const last = task.runs.at(-1);
    if (!last) return card;
    const actions = element('div');
    actions.className = 'actions';
    const submitReview = (decision, feedback = '') => action(view, () => api(
      `/projects/${id}/tasks/${encodeURIComponent(task.key)}/review`,
      {run:last.id, decision, note:feedback}
    ));
    if (task.state === 'running') {
      actions.append(button('Cancelar tarea', () => void action(view, () => api('/runs/' + last.id + '/cancel', {})), true));
    } else if (task.state === 'review') {
      actions.append(button('Aprobar entrega', () => void submitReview('approve')));
      if (task.runs.length < 3) {
        const correction = element('input');
        correction.placeholder = 'Qué debe corregir';
        correction.setAttribute('aria-label','Corrección para ' + task.key);
        actions.append(correction,button('Pedir corrección', () => {
          if (!correction.value.trim()) { correction.focus(); return; }
          void submitReview('revise', correction.value);
        }, true));
      }
    } else if (['failed','cancelled','interrupted'].includes(task.state) && task.runs.length < 3) {
      actions.append(button('Reintentar tarea', () => void submitReview('retry')));
    }
    if (actions.childElementCount) card.append(actions);
    return card;
  }

  $('generate-draft').onclick = async () => {
    if (!$('project-title').reportValidity() || !$('objective').reportValidity()) return;
    const view = generation;
    const title = $('project-title').value;
    const objective = $('objective').value;
    $('generate-draft').disabled = true;
    try {
      const created = await api('/plan-drafts',{title,objective});
      if (view !== generation) return;
      await openDraft(created.id);
      await list();
      note('');
    } catch (error) {
      if (view === generation) note(error.message);
    } finally {
      $('generate-draft').disabled = draftState === 'running';
    }
  };
  $('cancel-draft').onclick = async () => {
    if (!draft) return;
    const view = generation;
    try {
      await api('/runs/' + draft + '/cancel', {});
      if (view === generation) $('draft-status').textContent = 'Cancelando el borrador…';
    } catch (error) {
      if (view === generation) note(error.message);
    }
  };

  $('new-project').onclick = showForm;
  $('project-refresh').onclick = () => void refresh(generation).catch(error => note(error.message));
  $('add-task').onclick = () => {
    if ($('task-fields').children.length < 20) taskFields();
  };
  $('example-plan').onclick = () => {
    $('project-title').value = 'Informe de mantenimiento de ejemplo';
    $('objective').value = 'Reunir hallazgos simulados y preparar un informe para revisión.';
    $('task-fields').replaceChildren();
    taskFields({key:'inventario',role:'researcher',instruction:'Prepará un inventario ficticio de dos servidores Ubuntu.'});
    taskFields({key:'criterios',role:'researcher',instruction:'Definí criterios para priorizar actualizaciones.'});
    taskFields({key:'informe',role:'executor',instruction:'Escribí el informe usando los dos entregables aprobados.',depends_on:['inventario','criterios']});
  };
  $('plan-form').onsubmit = async event => {
    event.preventDefault();
    const view = generation;
    const submit = event.target.querySelector('button[type=submit]');
    submit.disabled = true;
    try {
      const tasks = [...$('task-fields').children].map(card => {
        const value = name => card.querySelector(`[name=${name}]`).value.trim();
        return {key:value('key'),role:value('role'),instruction:value('instruction'),
          depends_on: value('dependencies').split(',').map(text => text.trim()).filter(Boolean)};
      });
      const path = draft ? `/plan-drafts/${draft}/publish` : '/projects';
      const created = await api(path,{title:$('project-title').value,objective:$('objective').value,tasks});
      if (generation !== view) return;
      await open(created.id);
      await list();
      note('Plan guardado. Activá el proyecto para empezar.');
    } catch (error) { note(error.message); }
    finally { submit.disabled = !!draftState && draftState !== 'completed'; }
  };
  return {show,hide,reset};
}
