let token='',projectId=null;
let vpsPatching = false;
let features = {};
let demo = false;
const $=id=>document.getElementById(id);
const status=message=>{$('status').textContent=message;};
async function api(path,body){const response=await fetch(`/api/v1${path}`,{method:body?'POST':'GET',headers:{Authorization:`Bearer ${token}`,...(body?{'Content-Type':'application/json'}:{})},...(body?{body:JSON.stringify(body)}:{})});const data=await response.json();if(!response.ok)throw new Error(data.message??data.error??'Solicitud rechazada');return data;}
function action(label,fn){const button=document.createElement('button');button.textContent=label;button.onclick=()=>Promise.resolve().then(fn).catch(error=>status(error.message));return button;}
async function refresh(){const {projects}=await api('/projects');$('projects').replaceChildren(...projects.map(project=>{const li=document.createElement('li');li.append(action(`${project.name} · ${project.paused?'pausado':'activo'}`,()=>openProject(project.id)));return li;}));}
async function openProject(id){projectId=id;const snapshot=await api(`/projects/${id}`);$('project-name').textContent=snapshot.project.name;$('budget').textContent=`Tokens: ${snapshot.project.consumed} consumidos · ${snapshot.project.reserved} reservados · límite ${snapshot.project.token_limit}`;$('controls').hidden=false;loadProjectExtras(id);$('tasks').replaceChildren(...snapshot.tasks.map(task=>{const div=document.createElement('div');div.className='task';const title=document.createElement('h3');title.textContent=`${task.key} · ${task.role}`;const state=document.createElement('p');state.className='state';state.textContent=task.status;div.append(title,state,action('Ver intentos y entregas',()=>detail(task.id,div)));if(task.status==='waiting_input')div.append(action('Responder pregunta',async()=>{const detail=await api(`/tasks/${task.id}`);const question=detail.messages.filter(m=>m.type==='question').at(-1)?.content??'Información necesaria';const content=prompt(question);if(!content)return;await api(`/tasks/${task.id}/input`,{version:task.version,content});await openProject(id);}));if(task.status==='reviewing'){div.append(action('Aceptar entrega',async()=>{const evidence=prompt('Evidencia de cumplimiento de los criterios:');if(!evidence)return;await api(`/tasks/${task.id}/review`,{version:task.version,decision:'accept',evidence});await openProject(id);}),action('Pedir corrección',async()=>{const defect=prompt('Defecto concreto a corregir:');if(!defect)return;await api(`/tasks/${task.id}/review`,{version:task.version,decision:'reject',evidence:defect,defects:[defect]});await openProject(id);}));}if(!['completed','cancelled'].includes(task.status))div.append(action('Cancelar tarea y descendientes',async()=>{await api(`/tasks/${task.id}/cancel`,{version:task.version});await openProject(id);}));if(['failed','needs_reconciliation','cancelled','blocked'].includes(task.status))div.append(action('Reintentar tras comprobar efectos',async()=>{const evidence=prompt('Describe cómo comprobaste los efectos del intento anterior:');if(!evidence)return;await api(`/tasks/${task.id}/retry`,{version:task.version,reconciled:true,evidence});await openProject(id);}));return div;}));const {events}=await api(`/events?projectId=${id}&cursor=0`);$('events').replaceChildren(...events.map(event=>{const li=document.createElement('li');li.textContent=`${new Date(event.occurred_at).toLocaleString()} · ${event.type} · ${event.task_id??'proyecto'}`;return li;}));}
async function detail(id,div){div.querySelector('.detail')?.remove();const result=await api(`/tasks/${id}`);const box=document.createElement('div');box.className='detail';for(const artifact of result.artifacts)box.append(action(`Descargar ${artifact.name}`,async()=>{const response=await fetch(`/api/v1/artifacts/${artifact.id}`,{headers:{Authorization:`Bearer ${token}`}});if(!response.ok)throw new Error('Descarga rechazada');const url=URL.createObjectURL(await response.blob());const link=document.createElement('a');link.href=url;link.download=artifact.name;link.click();setTimeout(()=>URL.revokeObjectURL(url),1000);}));for(const approval of result.approvals.filter(a=>a.status==='pending')){const pre=document.createElement('pre');pre.textContent=JSON.stringify(approval.action,null,2);box.append(pre,...['approved','denied'].map(decision=>action(decision==='approved'?'Aprobar acción exacta':'Denegar',async()=>{await api(`/approvals/${approval.id}/resolve`,{version:approval.version,actionHash:approval.action_hash,decision});await openProject(projectId);})));}const pre=document.createElement('pre');pre.textContent=JSON.stringify(result.attempts.map(({number,status,model,usage,usage_estimated,error})=>({number,status,model,usage,usage_estimated,error})),null,2);box.append(pre);div.append(box);}
$('login').onsubmit=async event=>{event.preventDefault();token=new FormData(event.target).get('token');try{await refresh();({features,demo}=await api('/capabilities'));$('demo-banner').hidden=!demo;$('vps').hidden=!features.vpsReport;vpsPatching=features.vpsPatches;$('auth').hidden=true;$('workspace').hidden=false;event.target.reset();status('Conectado.');if(!$('vps').hidden)startVpsReports();$('show-chat').hidden=!features.chatSessions;}catch(error){token='';status(error.message);}};
$('create').onsubmit=async event=>{event.preventDefault();const data=Object.fromEntries(new FormData(event.target));try{const result=await api('/requests',{...data,tokenLimit:Number(data.tokenLimit),source:'web',externalId:crypto.randomUUID()});await refresh();await openProject(result.projectId);event.target.reset();}catch(error){status(error.message);}};
$('plan').onsubmit=async event=>{event.preventDefault();try{if(!projectId)throw new Error('Selecciona un proyecto.');await api(`/projects/${projectId}/plans`,JSON.parse(new FormData(event.target).get('definition')));await openProject(projectId);status('Plan guardado.');}catch(error){status(error.message);}};
for(const cmd of ['pause','resume'])$(''+cmd).onclick=()=>api(`/projects/${projectId}/${cmd}`,{}).then(()=>openProject(projectId)).catch(error=>status(error.message));
$('refresh').onclick=()=>refresh().catch(error=>status(error.message));$('reload-project').onclick=()=>openProject(projectId).catch(error=>status(error.message));$('logout').onclick=()=>{token='';projectId=null;resetChat();stopVpsReports();$('automation-list').replaceChildren();$('memory-list').replaceChildren();$('workspace').hidden=true;$('auth').hidden=false;$('projects').replaceChildren();$('tasks').replaceChildren();$('events').replaceChildren();status('Desconectado.');};

let vpsTimer;
let vpsVoiceEnabled = false;
let lastVpsNotice;
let renderedVpsNotice;
let vpsAudioUrl;
let vpsAudioRequest;
let vpsRequest;
const vpsAudio = new Audio();

function stopVpsAudio() {
  vpsAudio.pause();
  vpsAudio.removeAttribute('src');
  if (vpsAudioUrl) URL.revokeObjectURL(vpsAudioUrl);
  vpsAudioUrl = undefined;
}

async function listenVpsNotice() {
  vpsAudioRequest?.abort();
  const controller = new AbortController();
  vpsAudioRequest = controller;
  const session = token;
  try {
    const response = await fetch('/api/v1/vps/report/audio', {headers: {Authorization: `Bearer ${session}`}, signal: controller.signal});
    if (!response.ok) throw new Error();
    const audio = await response.blob();
    if (controller.signal.aborted || !session || session !== token) return;
    stopVpsAudio();
    vpsAudioUrl = URL.createObjectURL(audio);
    vpsAudio.src = vpsAudioUrl;
    await vpsAudio.play();
  } catch {
    if (!controller.signal.aborted && session === token) status('No se pudo reproducir la voz. Podés leer el aviso o volver a pulsar Escuchar aviso.');
  }
}

function startVpsReports() {
  clearInterval(vpsTimer);
  void refreshVpsReport();
  vpsTimer = setInterval(() => void refreshVpsReport(), 60_000);
}

function stopVpsReports() {
  clearInterval(vpsTimer);
  closePatchPanel();
  vpsRequest?.abort();
  vpsVoiceEnabled = false;
  vpsAudioRequest?.abort();
  lastVpsNotice = undefined;
  renderedVpsNotice = undefined;
  $('vps-voice').setAttribute('aria-pressed', 'false');
  $('vps-voice').textContent = 'Activar avisos por voz';
  $('vps-report').replaceChildren();
  $('vps-notice').textContent = '';
  $('vps-listen').disabled = true;
  stopVpsAudio();
}

$('vps-voice').onclick = () => {
  vpsVoiceEnabled = !vpsVoiceEnabled;
  $('vps-voice').setAttribute('aria-pressed', String(vpsVoiceEnabled));
  $('vps-voice').textContent = vpsVoiceEnabled ? 'Silenciar avisos' : 'Activar avisos por voz';
  if (vpsVoiceEnabled && !$('vps-listen').disabled) {
    lastVpsNotice = renderedVpsNotice;
    void listenVpsNotice();
  }
  else if (!vpsVoiceEnabled) {
    vpsAudioRequest?.abort();
    stopVpsAudio();
  }
};
$('vps-listen').onclick = listenVpsNotice;
$('vps-refresh').onclick = () => refreshVpsReport(true);

async function refreshVpsReport(force = false) {
  if (vpsRequest) return;
  const controller = new AbortController();
  vpsRequest = controller;

  const box = $('vps-report');
  const append = (tag, text) => {
    const element = document.createElement(tag);
    element.textContent = text;
    box.append(element);
  };
  try {
    const response = await fetch('/api/v1/vps/report', {
      headers: {Authorization: `Bearer ${token}`},
      signal: controller.signal
    });
    if (!response.ok) throw new Error();
    const report = await response.json();
    if (controller.signal.aborted) return;
    const noticeKey = `${report.startedAt}:${report.stale}`;
    if (!force && renderedVpsNotice === noticeKey) return;
    renderedVpsNotice = noticeKey;
    $('vps-notice').textContent = report.notice.message;
    $('vps-listen').disabled = false;
    if (vpsVoiceEnabled && report.notice.needsAttention && lastVpsNotice !== noticeKey) {
      lastVpsNotice = noticeKey;
      void listenVpsNotice();
    }
    box.replaceChildren();
    append('p', (report.stale ? 'Informe desactualizado · ' : '') + report.startedAt);
    for (const [host, entry] of Object.entries(report.hosts)) {
      append('h3', host);
      if (vpsPatching) {
        const manual = entry.policy === 'manual';
        box.append(action((manual ? 'Revisar parches de ' : 'Historial de parches de ') + host,
          () => openPatchPanel(host, manual)));
      }
      if (entry.error) { append('p', entry.error); continue; }
      const r = entry.result;
      append('p', [r.os, r.mode === 'patch' ? 'Mantenimiento' : 'Solo consulta',
        r.pending.length + ' parches pendientes', r.rebootRequired && 'Reinicio pendiente'].filter(Boolean).join(' · '));
      if (r.pending.length) {
        const advisoryLabels = {
          recent: 'Cruce con los últimos 50 avisos de Ubuntu. Una fila sin avisos puede tener avisos anteriores.',
          unavailable: 'No se pudieron consultar los avisos de Ubuntu.',
          unsupported: 'El servidor no informó una versión compatible con el cruce de avisos.'
        };
        append('p', advisoryLabels[r.advisoryStatus] ?? 'Informe anterior sin avisos vinculados.');
      }
      for (const pkg of r.pending) {
        append('div', pkg.package + ' ' + pkg.installed + ' → ' + pkg.security + (pkg.held ? ' (retenido)' : ''));
        const notices = document.createElement('ul');
        for (const notice of pkg.advisories ?? []) {
          const item = document.createElement('li');
          const link = document.createElement('a');
          link.href = 'https://ubuntu.com/security/notices/' + encodeURIComponent(notice.id);
          link.textContent = notice.id;
          item.append(link, ' · Corrección en ' + notice.fixed);
          if (notice.cves.length) item.append(' · ' + notice.cves.join(', '));
          notices.append(item);
        }
        if (notices.childElementCount) box.append(notices);
      }
    }
    for (const [source, feed] of Object.entries(report.feeds)) {
      append('h3', new URL(source).hostname);
      if (feed.error) append('p', feed.error);
      else for (const item of feed.items) append('p', item.title + ' · ' + item.date);
    }
  } catch {
    if (!controller.signal.aborted) {
      renderedVpsNotice = undefined;
      $('vps-notice').textContent = 'No se pudo consultar el informe.';
      $('vps-listen').disabled = true;
      box.replaceChildren();
    }
  } finally {
    vpsRequest = undefined;
  }
}

let patchPanelRevision = 0;
let patchTimer;

function closePatchPanel() {
  patchPanelRevision++;
  clearTimeout(patchTimer);
  $('vps-patches').replaceChildren();
  $('vps-patches').hidden = true;
}

const patchLabels = {
  simulating: 'Simulando con APT…',
  applying: 'Aplicando y verificando las versiones aprobadas…',
  ready: 'Revisá las versiones antes de aprobar.',
  empty: 'La simulación no encontró actualizaciones aplicables.',
  blocked: 'APT requiere cambios adicionales. Revisá este servidor antes de continuar.',
  changed: 'Los paquetes disponibles cambiaron. Generá otra simulación.',
  disabled: 'Este VPS tiene deshabilitada la instalación de parches.',
  applied: 'Versiones aprobadas instaladas y verificadas.',
  unknown: 'Resultado sin confirmar. Revisá el VPS antes de iniciar otra operación.',
  failed: 'La simulación falló. Consultá el registro del agente.'
};

const patchLabel = state => demo && state === 'applied'
  ? 'Aplicación simulada y verificada.' : patchLabels[state] ?? state;

async function openPatchPanel(host, manual) {
  closePatchPanel();
  const revision = patchPanelRevision;
  const box = $('vps-patches');
  box.hidden = false;
  const header = document.createElement('h3');
  header.textContent = 'Parches de ' + host;
  const content = document.createElement('div');
  content.setAttribute('aria-live', 'polite');
  box.append(header, action('Cerrar', closePatchPanel), content);
  const current = () => revision === patchPanelRevision && !!token;
  let busy = false;

  async function update(path, body) {
    if (busy || !current()) return;
    busy = true;
    for (const button of content.querySelectorAll('button')) button.disabled = true;
    try {
      const {job} = await api(path, body);
      if (current()) {
        render(job);
        if (body?.fingerprint && job?.state === 'applied') void refreshVpsReport(true);
      }
    } catch (error) {
      if (current()) {
        content.textContent = error.message;
        content.append(action('Volver a consultar', () => openPatchPanel(host, manual)));
      }
    } finally { busy = false; }
  }

  function render(job) {
    const expired = job?.state === 'ready' && Date.now() >= job.expiresAt * 1000;
    content.textContent = expired ? 'La simulación venció. Generá una nueva.'
      : job ? patchLabel(job.state) : 'Sin simulación para este servidor.';
    if (job?.result?.packages?.length) {
      const list = document.createElement('ul');
      for (const item of job.result.packages) {
        const row = document.createElement('li');
        row.textContent = item.package + ' · ' + item.installed + ' → ' + item.security;
        list.append(row);
      }
      content.append(list);
    }
    if (job?.state === 'applied') {
      const pending = document.createElement('p');
      pending.textContent = `${job.verification.pending.length} parches siguen pendientes tras la verificación.`;
      content.append(pending);
    }
    if (job?.verification?.rebootRequired) {
      const reboot = document.createElement('p');
      reboot.textContent = 'El servidor informa que requiere un reinicio.';
      content.append(reboot);
    }
    if (job && ['simulating', 'applying'].includes(job.state)) {
      patchTimer = setTimeout(() => void update('/vps/patches/' + job.id), 2000);
      return;
    }
    if (manual && job?.state === 'ready' && !expired) {
      content.append(action(demo ? 'Aprobar la aplicación simulada' : 'Aprobar e instalar estas versiones', () =>
        update('/vps/patches/' + job.id + '/approve', {fingerprint: job.result.fingerprint})));
    }
    if (manual) content.append(action('Simular actualizaciones', () => update('/vps/patches', {host})));
  }
  const history = document.createElement('details');
  const summary = document.createElement('summary');
  summary.textContent = 'Historial de operaciones';
  const list = document.createElement('ol');
  const navigation = document.createElement('div');
  const description = document.createElement('div');
  description.setAttribute('aria-live', 'polite');
  history.append(summary, list, navigation, description);
  box.append(history);
  const historyUrl = '/vps/patches/history/' + encodeURIComponent(host);
  let loadingHistory = false;
  let selectedReceipt;

  async function showReceipt(id) {
    selectedReceipt = id;
    description.textContent = 'Cargando comprobante…';
    try {
      const {job} = await api('/vps/patches/' + id);
      if (!current() || selectedReceipt !== id) return;
      description.textContent = patchLabel(job.state);
      for (const pkg of job.result?.packages ?? []) {
        const line = document.createElement('div');
        line.textContent = pkg.package + ' · ' + pkg.installed + ' → ' + pkg.security;
        description.append(line);
      }
      if (job.verification?.rebootRequired) {
        const line = document.createElement('p');
        line.textContent = 'El VPS informó un reinicio pendiente.';
        description.append(line);
      }
    } catch (error) {
      if (current() && selectedReceipt === id) description.textContent = error.message;
    }
  }

  async function loadHistory(before) {
    if (loadingHistory || !current()) return;
    loadingHistory = true;
    navigation.textContent = 'Cargando historial…';
    try {
      const {history: page} = await api(historyUrl + (before ? '?before=' + before : ''));
      if (!current()) return;
      if (!before) list.replaceChildren();
      for (const job of page.jobs) {
        const row = document.createElement('li');
        const date = new Date(job.createdAt * 1000).toLocaleString();
        const approved = job.approvedAt ? ' · Aprobado ' + new Date(job.approvedAt * 1000).toLocaleString() : '';
        const finished = job.finishedAt ? ' · Terminó ' + new Date(job.finishedAt * 1000).toLocaleString() : '';
        row.append(date + ' · ' + (patchLabel(job.state)) + approved + finished + ' ',
          action('Ver comprobante', () => showReceipt(job.id)));
        list.append(row);
      }
      navigation.replaceChildren(action('Actualizar historial', () => loadHistory()));
      if (!list.childElementCount) navigation.prepend('Sin operaciones registradas. ');
      if (page.nextBefore) navigation.append(action('Ver anteriores', () => loadHistory(page.nextBefore)));
    } catch (error) {
      if (current()) {
        navigation.textContent = error.message + ' ';
        navigation.append(action('Volver a cargar', () => loadHistory(before)));
      }
    } finally { loadingHistory = false; }
  }
  history.ontoggle = () => { if (history.open) void loadHistory(); };

  await update('/vps/patches/recent/' + encodeURIComponent(host));
}

function loadProjectExtras(id) {
  $('project-automation').hidden = !features.automations;
  $('project-memory').hidden = !features.memory;
  if ($('project-automation').open && features.automations) void showAutomations(id);
  if ($('project-memory').open && features.memory) void showMemory(id);
}

async function showAutomations(id) {
  const box = $('automation-list');
  box.textContent = 'Consultando automatizaciones…';
  try {
    const {automations} = await api(`/projects/${id}/automations`);
    if (id !== projectId) return;
    box.replaceChildren();
    if (!automations.length) box.textContent = 'Este proyecto no tiene automatizaciones.';
    for (const automation of automations) {
      const row = document.createElement('p');
      const schedule = automation.paused ? 'Pausada' : 'Próxima ejecución: ' + new Date(automation.next_at).toLocaleString();
      row.textContent = `${automation.name} · cada ${automation.interval_seconds} s · ${schedule} `;
      row.append(action(automation.paused ? 'Activar automatización' : 'Pausar automatización', async () => {
        await api(`/automations/${automation.id}/${automation.paused ? 'resume' : 'pause'}`, {});
        if (id === projectId) await showAutomations(id);
      }));
      box.append(row);
    }
  } catch (error) {
    if (id === projectId) box.textContent = error.message;
  }
}

async function showMemory(id) {
  const box = $('memory-list');
  box.textContent = 'Consultando memoria y auditoría…';
  try {
    const [{memories}, {entries}] = await Promise.all([
      api(`/projects/${id}/memories`), api(`/projects/${id}/audit`)
    ]);
    if (id !== projectId) return;
    box.replaceChildren();
    for (const entry of memories) {
      const row = document.createElement('p');
      row.textContent = `${entry.key} · ${entry.content} · ${entry.source}`;
      box.append(row);
    }
    const list = document.createElement('ul');
    for (const entry of entries) {
      const row = document.createElement('li');
      row.textContent = `${new Date(entry.occurred_at).toLocaleString()} · ${entry.operation}`;
      list.append(row);
    }
    box.append(memories.length ? '' : 'Todavía no hay recuerdos guardados en el proyecto. ', list);
  } catch (error) {
    if (id === projectId) box.textContent = error.message;
  }
}
$('project-automation').ontoggle = () => {
  if ($('project-automation').open && projectId) void showAutomations(projectId);
};
$('project-memory').ontoggle = () => {
  if ($('project-memory').open && projectId) void showMemory(projectId);
};

let chatSession;
let chatModel;
let chatBefore;
let chatView = 0;
let chatTimer;
let chatSending = false;
let turns = [];

function chatNotice(message) {
  $('chat-notice').textContent = message;
}

function selectWorkspace(chatOpen) {
  $('chat-page').hidden = !chatOpen;
  $('project-page').hidden = chatOpen;
  $('show-chat').setAttribute('aria-pressed', String(chatOpen));
  $('show-projects').setAttribute('aria-pressed', String(!chatOpen));
}

function resetChat() {
  selectWorkspace(false);
  stopCodexPolling();
  chatView++;
  chatSession = undefined;
  chatModel = undefined;
  chatBefore = null;
  chatSending = false;
  turns = [];
  clearTimeout(chatTimer);
  chatNotice('');
  $('chat-title').textContent = 'Seleccioná o creá una conversación';
  $('chat-sessions').replaceChildren();
  $('chat-messages').replaceChildren();
  $('chat-create').reset();
  $('chat-compose').reset();
  $('chat-thread').hidden = true;
}

async function loadChats() {
  const sessionToken = token;
  const response = await api('/chat/sessions');
  if (!sessionToken || sessionToken !== token) return;
  chatModel = response.model;
  $('chat-model').textContent = chatModel ? `Modelo configurado: ${chatModel}` : 'Configurá un modelo para enviar mensajes.';
  $('chat-setup').hidden = !!features.codexLink || (!!chatModel && !chatModel.startsWith('opencode/'));
  $('chat-sessions').replaceChildren(...response.sessions.map(session => {
    const item = document.createElement('li');
    item.dataset.id = session.id;
    const button = action(session.title, () => openChat(session.id));
    if (session.id === chatSession) button.setAttribute('aria-current', 'true');
    item.append(button);
    return item;
  }));
  if (!chatSession && response.sessions.length) await openChat(response.sessions[0].id);
}

function renderChat() {
  const fragments = [];
  for (const turn of turns) {
    const entries = [['Vos', turn.prompt]];
    if (turn.state === 'completed') entries.push(['Asistente', turn.answer]);
    else if (turn.state === 'failed') entries.push(['Estado', turn.error]);
    else entries.push(['Asistente', 'Preparando una respuesta…']);
    for (const [role, content] of entries) {
      const row = document.createElement('article');
      row.className = role === 'Vos' ? 'chat-entry chat-owner' : 'chat-entry';
      const title = document.createElement('strong');
      title.textContent = role;
      const body = document.createElement('p');
      body.textContent = content;
      row.append(title, body);
      fragments.push(row);
    }
  }
  if (!fragments.length) {
    const empty = document.createElement('p');
    empty.textContent = 'Enviá el primer mensaje para empezar.';
    fragments.push(empty);
  }
  $('chat-messages').replaceChildren(...fragments);
  $('chat-older').hidden = !chatBefore;
  $('chat-older').disabled = chatSending;
  $('chat-send').disabled = !chatModel || chatSending || turns.some(turn => turn.state === 'pending');
}

async function openChat(id) {
  const view = ++chatView;
  clearTimeout(chatTimer);
  chatSession = id;
  chatSending = false;
  $('chat-prompt').value = '';
  $('chat-thread').hidden = true;
  for (const button of $('chat-sessions').querySelectorAll('[aria-current]')) button.removeAttribute('aria-current');
  const index = [...$('chat-sessions').children].find(item => item.dataset.id === id);
  index?.querySelector('button')?.setAttribute('aria-current', 'true');
  chatNotice('');
  await readChat(view);
}

async function readChat(view, older = false) {
  const data = await api(`/chat/sessions/${chatSession}${older ? '?before=' + chatBefore : ''}`);
  if (view !== chatView) return;
  turns = older ? [...data.turns, ...turns] : data.turns;
  chatBefore = data.before;
  $('chat-title').textContent = data.session.title;
  $('chat-thread').hidden = false;
  renderChat();
  const pending = turns.some(turn => turn.state === 'pending');
  clearTimeout(chatTimer);
  if (pending) chatTimer = setTimeout(() => {
    void readChat(view).catch(error => { if (view === chatView) chatNotice(error.message); });
  }, 2500);
}

$('show-chat').onclick = () => {
  selectWorkspace(true);
  $('codex-setup').hidden = !features.codexLink;
  if (features.codexLink) void refreshCodex(token);
  void loadChats().catch(error => status(error.message));
};
$('show-projects').onclick = () => { stopCodexPolling(); selectWorkspace(false); };
$('chat-older').onclick = () => {
  $('chat-older').disabled = true;
  void readChat(chatView, true).catch(error => chatNotice(error.message))
    .finally(() => { $('chat-older').disabled = false; });
};
$('chat-create').onsubmit = async event => {
  event.preventDefault();
  const title = $('chat-title-input').value.trim();
  if (!title) return;
  const sessionToken = token;
  $('chat-new').disabled = true;
  try {
    const {session} = await api('/chat/sessions', {title});
    if (sessionToken !== token) return;
    event.target.reset();
    await openChat(session.id);
    await loadChats();
    $('chat-prompt').focus();
  } catch (error) {
    if (sessionToken === token) status(error.message);
  } finally { $('chat-new').disabled = false; }
};
$('chat-compose').onsubmit = async event => {
  event.preventDefault();
  const prompt = $('chat-prompt').value.trim();
  if (!chatSession || !prompt || $('chat-send').disabled) return;
  const view = chatView;
  chatSending = true;
  chatNotice('Enviando mensaje…');
  turns.push({prompt, state: 'pending'});
  renderChat();
  $('chat-prompt').value = '';
  let errorMessage = '';
  try {
    const {turn} = await api(`/chat/sessions/${chatSession}/turns`, {requestId: crypto.randomUUID(), prompt});
    if (turn.state === 'failed') errorMessage = turn.error;
  } catch (error) {
    errorMessage = error.message;
    if (view === chatView && !$('chat-prompt').value) $('chat-prompt').value = prompt;
  }
  if (view !== chatView) return;
  chatSending = false;
  turns.pop();
  try { await readChat(view); }
  catch (error) { errorMessage ||= error.message; }
  if (view !== chatView) return;
  renderChat();
  chatNotice(errorMessage);
};

let codexTimer;

function stopCodexPolling() {
  clearTimeout(codexTimer);
  $('codex-code').textContent = '';
  $('codex-open').removeAttribute('href');
  $('codex-code-box').hidden = true;
}

function codexIsOpen(sessionToken) {
  return !!sessionToken && sessionToken === token && !$('chat-page').hidden;
}

function showCodexLink(link, sessionToken) {
  stopCodexPolling();
  const busy = ['starting', 'waiting'].includes(link.state);
  $('codex-link').disabled = busy;
  if (link.state === 'waiting') {
    $('codex-code').textContent = link.code;
    $('codex-open').href = link.url;
    $('codex-code-box').hidden = false;
  }
  if (busy) {
    $('codex-status').textContent = link.state === 'starting' ? 'Solicitando el código…' : 'Esperando que autorices en OpenAI…';
    codexTimer = setTimeout(async () => {
      try {
        const response = await api('/chat/codex/device');
        if (!codexIsOpen(sessionToken)) return;
        if (response.link.state === 'authorized') await refreshCodex(sessionToken);
        else showCodexLink(response.link, sessionToken);
      } catch (error) {
        if (codexIsOpen(sessionToken)) {
          $('codex-status').textContent = error.message;
          $('codex-link').disabled = false;
        }
      }
    }, 2000);
  } else if (link.state === 'failed') {
    $('codex-status').textContent = link.message;
  }
}

async function refreshCodex(sessionToken) {
  try {
    const state = await api('/chat/codex');
    if (!codexIsOpen(sessionToken)) return;
    const select = $('codex-model');
    const existing = state.selected ?? (chatModel?.startsWith('opencode/openai/') ? chatModel.split('/').at(-1) : null);
    const placeholder = new Option('Elegí un modelo', '', true, true);
    placeholder.disabled = true;
    select.replaceChildren(placeholder, ...state.models.map(model => new Option(model.name + ' · ' + model.id, model.id)));
    if (state.models.some(model => model.id === existing)) select.value = existing;
    $('codex-select').hidden = !state.models.length;
    $('codex-link').textContent = state.connected ? 'Vincular otra cuenta de Codex' : 'Vincular Codex';
    $('codex-status').textContent = state.connected ? 'OpenCode tiene acceso a OpenAI.'
      : state.link.state === 'authorized' ? 'Autorización completada. Actualizá los modelos si aún no aparecen.'
      : 'Vinculá tu cuenta para listar los modelos.';
    showCodexLink(state.link, sessionToken);
  } catch (error) {
    if (codexIsOpen(sessionToken)) {
      $('codex-status').textContent = error.message;
      $('codex-link').disabled = false;
    }
  }
}

$('codex-refresh').onclick = () => void refreshCodex(token);
$('codex-link').onclick = async () => {
  const sessionToken = token;
  $('codex-link').disabled = true;
  $('codex-status').textContent = 'Solicitando el código…';
  try {
    const {link} = await api('/chat/codex/device', {});
    if (codexIsOpen(sessionToken)) showCodexLink(link, sessionToken);
  } catch (error) {
    if (codexIsOpen(sessionToken)) {
      $('codex-status').textContent = error.message;
      $('codex-link').disabled = false;
    }
  }
};
$('codex-select').onsubmit = async event => {
  event.preventDefault();
  const sessionToken = token;
  $('codex-use').disabled = true;
  try {
    const {model} = await api('/chat/codex/model', {modelId: $('codex-model').value});
    if (!codexIsOpen(sessionToken)) return;
    chatModel = model;
    $('chat-model').textContent = `Modelo configurado: ${model}`;
    $('codex-status').textContent = 'Modelo guardado para el chat.';
    renderChat();
  } catch (error) {
    if (codexIsOpen(sessionToken)) $('codex-status').textContent = error.message;
  } finally { $('codex-use').disabled = false; }
};
