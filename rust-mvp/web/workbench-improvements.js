const $ = id => document.getElementById(id);
const base = '/workbench/improvements';
const states = {
  running:'Pruebas en curso', passed:'Pruebas aprobadas', failed:'Pruebas fallidas',
  cancelled:'Pruebas canceladas', timed_out:'Se agotó el tiempo de prueba',
  interrupted:'Interrumpidas al reiniciar el motor',
};

export function setupImprovements(api, {source, open}) {
  const panel = $('improvement-panel');
  const form = $('improvement-form');
  const repo = $('improvement-repo');
  const list = $('improvement-tasks');
  const status = $('improvement-status');
  const detail = $('improvement-detail');
  const test = $('improvement-test');
  const cancel = $('improvement-cancel');
  const log = $('improvement-log');
  let visible = false;
  let pending = false;
  let active;
  let timer;
  let epoch = 0;
  let selectedCheck;
  const taskURL = () => base + '/' + encodeURIComponent(list.value);

  function sync() {
    $('improvement-create').disabled = pending;
    list.disabled = pending;
    test.disabled = pending || selectedCheck?.state === 'running';
    cancel.disabled = pending;
    cancel.hidden = selectedCheck?.state !== 'running';
  }

  async function refresh(ticket) {
    clearTimeout(timer);
    if (!visible || !panel.open || !list.value || ticket !== epoch) return;
    const data = await api(taskURL());
    if (!visible || ticket !== epoch) return;
    active = data.task;
    selectedCheck = data.check;
    detail.hidden = false;
    $('improvement-title').textContent = active.objective;
    $('improvement-criterion').textContent = 'Aceptación · ' + active.acceptance;
    $('improvement-copy').textContent = active.branch + ' · ' + active.base_commit.slice(0, 12) + ' · ' + active.directory;
    const checkLabel = selectedCheck ? states[selectedCheck.state] : 'Todavía sin pruebas';
    $('improvement-check-state').textContent = selectedCheck
      ? checkLabel + ' · ' + (selectedCheck.finished_at || selectedCheck.started_at) + ' UTC'
      : checkLabel;
    list.options[list.selectedIndex].textContent = active.objective + ' · ' + checkLabel;
    const atBottom = log.scrollHeight - log.scrollTop - log.clientHeight < 24;
    const output = selectedCheck
      ? selectedCheck.output + (selectedCheck.truncated ? '\n\nSalida recortada.' : '') : '';
    log.hidden = !selectedCheck;
    if (log.textContent !== output) {
      log.textContent = output;
      if (atBottom) log.scrollTop = log.scrollHeight;
    }
    sync();
    if (selectedCheck?.state === 'running') {
      timer = setTimeout(() => refresh(ticket).catch(error => {
        if (ticket !== epoch) return;
        status.textContent = error.message;
        timer = setTimeout(() => load().catch(report), 1800);
      }), 850);
    }
  }

  function report(error) {
    if (visible) status.textContent = error.message;
  }

  async function load(id = list.value) {
    const ticket = ++epoch;
    clearTimeout(timer);
    if (!visible || !panel.open) return;
    const tasks = await api(base);
    if (!visible || ticket !== epoch) return;
    list.replaceChildren(...tasks.map(task => new Option(task.objective, task.id)));
    if (tasks.some(task => task.id === id)) list.value = id;
    active = undefined;
    selectedCheck = undefined;
    detail.hidden = true;
    if (tasks.length) await refresh(ticket);
    else status.textContent = 'Todavía no hay tareas.';
  }

  async function action(run) {
    if (pending) return;
    pending = true;
    const ticket = ++epoch;
    clearTimeout(timer);
    sync();
    status.textContent = '';
    try { await run(ticket); }
    catch (error) { if (ticket === epoch) report(error); }
    finally {
      pending = false;
      sync();
    }
  }

  form.onsubmit = event => {
    event.preventDefault();
    void action(async ticket => {
      status.textContent = 'Creando la tarea y su copia…';
      const task = await api(base, {
        repository:repo.value.trim(),
        objective:$('improvement-objective').value.trim(),
        acceptance:$('improvement-acceptance').value.trim(),
      });
      if (!visible || ticket !== epoch) return;
      $('improvement-objective').value = '';
      $('improvement-acceptance').value = '';
      status.textContent = 'Tarea creada.';
      await load(task.id).catch(report);
    });
  };

  list.onchange = () => {
    active = undefined;
    selectedCheck = undefined;
    detail.hidden = true;
    status.textContent = '';
    void refresh(++epoch).catch(report);
  };
  $('improvement-open').onclick = () => { if (active) open(active.directory, false); };
  $('improvement-diff').onclick = () => { if (active) open(active.directory, true); };
  test.onclick = () => void action(async ticket => {
    await api(taskURL() + '/test', {});
    await refresh(ticket);
  });
  cancel.onclick = () => void action(async ticket => {
    await api(taskURL() + '/cancel-test', {check:selectedCheck.id});
    await refresh(ticket);
  });

  panel.addEventListener('toggle', () => {
    if (!panel.open) {
      epoch++;
      clearTimeout(timer);
      return;
    }
    if (!repo.value) repo.value = source();
    void load().catch(report);
  });

  return {
    show() {
      visible = true;
      if (!repo.value) repo.value = source();
      if (panel.open) void load().catch(report);
    },
    hide() {
      visible = false;
      epoch++;
      clearTimeout(timer);
    },
    reset() {
      form.reset();
      list.replaceChildren();
      detail.hidden = true;
      panel.open = false;
      log.textContent = '';
      status.textContent = '';
      active = undefined;
      selectedCheck = undefined;
    },
  };
}
