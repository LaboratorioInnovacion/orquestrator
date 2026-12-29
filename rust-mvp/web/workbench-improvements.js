const $ = id => document.getElementById(id);
const base = '/workbench/improvements';
const states = {
  running:'Pruebas en curso', passed:'Pruebas aprobadas', failed:'Pruebas fallidas',
  cancelled:'Pruebas canceladas', timed_out:'Se agotó el tiempo de prueba',
  interrupted:'Interrumpidas al reiniciar el motor',
};

export function setupImprovements(api, {source, open, hasDraft, goChat}) {
  const panel = $('improvement-panel');
  const form = $('improvement-form');
  const repo = $('improvement-repo');
  const list = $('improvement-tasks');
  const status = $('improvement-status');
  const detail = $('improvement-detail');
  const test = $('improvement-test');
  const cancel = $('improvement-cancel');
  const agent = $('improvement-agent');
  const consent = $('improvement-agent-consent');
  const discardProgress = $('improvement-discard-progress');
  const proposalForm = $('improvement-proposal-form');
  const fileInput = $('improvement-proposal-files');
  const newFilesInput = $('improvement-new-files');
  const suggest = $('improvement-suggest');
  const useSuggestions = $('improvement-use-suggestions');
  const suggestionStatus = $('improvement-suggestion-status');
  const suggestions = $('improvement-suggestions');
  const preview = $('improvement-proposal-preview');
  const previewTest = $('improvement-preview-test');
  const diffs = $('improvement-proposal-diffs');
  const log = $('improvement-log');
  const prepareDelivery = $('improvement-prepare-delivery');
  let visible = false;
  let linkedChat;
  let pending = false;
  let active;
  let timer;
  let epoch = 0;
  let selectedCheck;
  let testProfile;
  let proposal;
  let renderedProposal;
  let suggestionPaths = [];
  let suggestionTask;
  const taskURL = () => base + '/' + encodeURIComponent(list.value);

  function sync() {
    $('improvement-create').disabled = pending;
    list.disabled = pending;
    const resumable = proposal?.resumable;
    test.disabled = pending || !testProfile || resumable || selectedCheck?.state === 'running';
    cancel.disabled = pending;
    cancel.textContent = selectedCheck?.agent ? 'Detener agente' : 'Cancelar pruebas';
    const reviewing = proposal?.state === 'pending';
    $('improvement-propose').disabled = pending || reviewing || resumable || proposalBusy();
    consent.disabled = pending || !testProfile || reviewing || proposalBusy() || selectedCheck?.state === 'running';
    agent.disabled = consent.disabled || !consent.checked;
    agent.textContent = resumable ? 'Reanudar agente' : 'Ejecutar agente local';
    discardProgress.hidden = !resumable;
    discardProgress.disabled = pending;
    suggest.disabled = $('improvement-propose').disabled;
    useSuggestions.disabled = suggest.disabled;
    useSuggestions.hidden = suggestionPaths.length === 0;
    $('improvement-approve').disabled = pending || selectedCheck?.state === 'running';
    $('improvement-approve-test').disabled = !testProfile || $('improvement-approve').disabled;
    previewTest.disabled = $('improvement-approve-test').disabled;
    prepareDelivery.disabled = pending || selectedCheck?.state === 'running';
    $('improvement-discard').disabled = pending;
    cancel.hidden = selectedCheck?.state !== 'running';
  }

  function renderDelivery(delivery) {
    $('improvement-delivery').hidden = !delivery;
    prepareDelivery.hidden = !delivery?.ready;
    const receipt = delivery?.receipt;
    const check = delivery?.check;
    $('improvement-delivery-status').textContent = receipt
      ? `Entrega local registrada · Rama ${receipt.branch} · Commit ${receipt.commit}. No se publicó.`
      : delivery?.message || (delivery?.ready ? 'La entrega no publica ni cambia de rama.' : '');
    $('improvement-delivery-evidence').hidden = !receipt;
    $('improvement-delivery-check').textContent = check
      ? `${check.agent ? 'Agente local' : 'Prueba previa'} · ${states[check.state]} · ${check.finished_at} UTC · Base ${check.base_commit} · Prueba ${check.id}`
      : 'Evidencia de pruebas';
    $('improvement-delivery-log').textContent = check
      ? check.output + (check.truncated ? '\n\nSalida recortada.' : '') : '';
  }

  const proposalBusy = () => ['generating','applying'].includes(proposal?.state);

  function renderProposal(next) {
    proposal = next;
    if (renderedProposal === next?.id + ':' + next?.state) return;
    renderedProposal = next?.id + ':' + next?.state;
    const labels = {
      generating: selectedCheck?.agent && selectedCheck?.proposal === next?.id
        ? 'El agente está trabajando en la copia temporal…' : 'Generando propuesta con Codex…',
      pending: 'Propuesta lista para revisar.',
      applying: 'Aplicando la propuesta…',
      applied: 'Propuesta aplicada en la copia de trabajo.',
      discarded: 'Propuesta descartada.',
      failed: 'La propuesta falló.',
      interrupted: 'La propuesta se interrumpió.',
    };
    $('improvement-proposal-state').textContent = next?.resumable
      ? 'El agente se interrumpió. Podés retomar el progreso guardado.'
      : next?.error || labels[next?.state] || '';
    $('improvement-proposal-summary').textContent = next?.summary || '';
    preview.hidden = next?.state !== 'pending' && next?.state !== 'applied';
    $('improvement-approve').hidden = next?.state !== 'pending';
    $('improvement-approve-test').hidden = next?.state !== 'pending';
    previewTest.hidden = next?.state !== 'pending';
    $('improvement-discard').hidden = next?.state !== 'pending';
    diffs.replaceChildren(...(next?.changes || []).map(change => {
      const file = document.createElement('details');
      file.open = true;
      const title = document.createElement('summary');
      title.textContent = change.revision === null ? 'Nuevo · ' + change.path : change.path;
      const diff = document.createElement('pre');
      for (const line of change.diff.split('\n')) {
        const row = document.createElement('span');
        if (line.startsWith('+') && !line.startsWith('+++ ')) row.className = 'diff-added';
        if (line.startsWith('-') && !line.startsWith('--- ')) row.className = 'diff-removed';
        row.textContent = line + '\n';
        diff.append(row);
      }
      file.append(title, diff);
      return file;
    }));
  }

  async function refresh(ticket) {
    clearTimeout(timer);
    if (!visible || !panel.open || !list.value || ticket !== epoch) return;
    const data = await api(taskURL());
    if (!visible || ticket !== epoch) return;
    active = data.task;
    if (suggestionTask !== active.id) {
      clearSuggestions();
      suggestionTask = active.id;
      proposalForm.reset();
      consent.checked = false;
    }
    selectedCheck = data.check;
    testProfile = data.test;
    $('improvement-test-profile-status').textContent = testProfile
      ? testProfile.command + ' · las pruebas se ejecutan con tus permisos locales.'
      : data.test_error || '';

    renderProposal(data.proposal);
    renderDelivery(data.delivery);
    detail.hidden = false;
    $('improvement-title').textContent = active.objective;
    $('improvement-criterion').textContent = 'Aceptación · ' + active.acceptance;
    $('improvement-copy').textContent = active.branch + ' · ' + active.base_commit.slice(0, 12) + ' · ' + active.directory;
    const type = selectedCheck?.agent ? 'Agente local · '
      : selectedCheck?.proposal
        ? (selectedCheck.proposal === proposal?.id ? 'Prueba previa · ' : 'Prueba previa de otra propuesta · ')
        : '';
    const baseCommit = selectedCheck?.base_commit ? ' · Commit ' + selectedCheck.base_commit.slice(0, 12) : '';
    const agentStates = {
      running:'En ejecución', passed:'Propuesta probada', failed:'Terminó sin propuesta verificada',
      cancelled:'Cancelado', timed_out:'Tiempo máximo alcanzado', interrupted:'Interrumpido al reiniciar el motor',
    };
    const checkLabel = selectedCheck
      ? type + (selectedCheck.agent ? agentStates : states)[selectedCheck.state]
      : 'Todavía sin pruebas';
    $('improvement-check-state').textContent = selectedCheck
      ? checkLabel + ' · ' + (selectedCheck.finished_at || selectedCheck.started_at) + ' UTC' + baseCommit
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
    if (selectedCheck?.state === 'running' || proposalBusy()) {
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
    const tasks = await api(linkedChat ? base + '?session=' + encodeURIComponent(linkedChat) : base);
    if (!visible || ticket !== epoch) return;
    list.replaceChildren(...tasks.map(task => new Option(task.objective, task.id)));
    if (tasks.some(task => task.id === id)) list.value = id;
    active = undefined;
    selectedCheck = undefined;
    renderProposal(undefined);
    renderDelivery(null);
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
        session_id:linkedChat,
        test_profile:$('improvement-test-profile').value,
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
    renderProposal(undefined);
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
  consent.onchange = sync;
  agent.onclick = () => void action(async ticket => {
    const resume = proposal?.resumable;
    await api(taskURL() + (resume ? '/agent/resume' : '/agent'), {
      allow_tests: consent.checked,
      ...(resume ? {proposal: proposal.id} : {}),
    });
    consent.checked = false;
    await refresh(ticket);
  });
  discardProgress.onclick = () => void action(async ticket => {
    await api(taskURL() + '/agent/discard', {proposal: proposal.id});
    consent.checked = false;
    await refresh(ticket);
  });
  cancel.onclick = () => void action(async ticket => {
    await api(taskURL() + '/cancel-test', {check:selectedCheck.id});
    await refresh(ticket);
  });

  function clearSuggestions() {
    suggestionPaths = [];
    suggestions.replaceChildren();
    suggestionStatus.textContent = '';
  }

  suggest.onclick = () => void action(async ticket => {
    clearSuggestions();
    sync();
    suggestionStatus.textContent = 'Buscando en la copia de trabajo…';
    try {
      const result = await api(taskURL() + '/suggestions', {});
      if (ticket !== epoch || !visible) {
        suggestionStatus.textContent = '';
        return;
      }
      suggestionPaths = result.files.map(file => file.path);
      suggestions.replaceChildren(...result.files.map(file => {
        const item = document.createElement('li');
        const path = document.createElement('code');
        path.textContent = file.path;
        const reason = document.createElement('span');
        const matches = [];
        if (file.path_terms.length) matches.push('Ruta: ' + file.path_terms.join(', '));
        if (file.content_terms.length) matches.push('Contenido: ' + file.content_terms.join(', '));
        reason.textContent = matches.join(' · ');
        item.append(path, reason);
        return item;
      }));
      const message = suggestionPaths.length
        ? 'Revisá las coincidencias antes de usar las rutas.'
        : 'No hubo coincidencias. Podés ingresar los archivos manualmente.';
      suggestionStatus.textContent = result.limited
        ? message + ' La búsqueda alcanzó su límite de archivos.'
        : message;
    } catch (error) {
      suggestionStatus.textContent = ticket === epoch ? error.message : '';
    }
  });

  useSuggestions.onclick = () => {
    fileInput.value = suggestionPaths.join('\n');
    fileInput.focus();
  };

  proposalForm.onsubmit = event => {
    event.preventDefault();
    void action(async ticket => {
      const paths = input => input.value.split('\n').map(path => path.trim()).filter(Boolean);
      await api(taskURL() + '/proposal', {files:paths(fileInput), new_files:paths(newFilesInput)});
      await refresh(ticket);
    });
  };
  function review(approve, runTests) {
    if (approve && hasDraft()) {
      status.textContent = 'Guardá o cerrá el archivo que estás editando antes de aplicar la propuesta.';
      return;
    }
    void action(async ticket => {
      const path = taskURL();
      try {
        await api(path + '/review', {proposal:proposal.id, approve});
        if (runTests) await api(path + '/test', {});
      } finally {
        await refresh(ticket);
      }
    });
  }
  previewTest.onclick = () => void action(async ticket => {
    await api(taskURL() + '/preview-test', {proposal:proposal.id});
    await refresh(ticket);
  });
  $('improvement-approve').onclick = () => review(true, false);
  $('improvement-approve-test').onclick = () => review(true, true);
  $('improvement-discard').onclick = () => review(false, false);
  prepareDelivery.onclick = () => void action(async ticket => {
    await api(taskURL() + '/delivery', {proposal:proposal.id});
    await refresh(ticket);
  });

  $('improvement-back-chat').onclick = goChat;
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
    show(chat, objective) {
      visible = true;
      if (linkedChat !== chat) {
        linkedChat = chat;
        $('improvement-objective').value = '';
        $('improvement-acceptance').value = '';
        list.replaceChildren();
        detail.hidden = true;
        active = undefined;
      }
      $('improvement-back-chat').hidden = !linkedChat;
      if (!repo.value) repo.value = source();
      if (objective) $('improvement-objective').value = objective;
      if (linkedChat && !panel.open) panel.open = true;
      else if (panel.open) void load().catch(report);
    },
    hide() {
      visible = false;
      epoch++;
      clearTimeout(timer);
    },
    reset() {
      form.reset();
      linkedChat = undefined;
      proposalForm.reset();
      consent.checked = false;
      clearSuggestions();
      suggestionTask = undefined;
      renderProposal(undefined);
      renderDelivery(null);
      list.replaceChildren();
      detail.hidden = true;
      panel.open = false;
      log.textContent = '';
      status.textContent = '';
      active = undefined;
      selectedCheck = undefined;
      testProfile = undefined;
    },
  };
}
