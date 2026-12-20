let token='',projectId=null;
const $=id=>document.getElementById(id);
const status=message=>{$('status').textContent=message;};
async function api(path,body){const response=await fetch(`/api/v1${path}`,{method:body?'POST':'GET',headers:{Authorization:`Bearer ${token}`,...(body?{'Content-Type':'application/json'}:{})},...(body?{body:JSON.stringify(body)}:{})});const data=await response.json();if(!response.ok)throw new Error(data.message??data.error??'Solicitud rechazada');return data;}
function action(label,fn){const button=document.createElement('button');button.textContent=label;button.onclick=()=>Promise.resolve().then(fn).catch(error=>status(error.message));return button;}
async function refresh(){const {projects}=await api('/projects');$('projects').replaceChildren(...projects.map(project=>{const li=document.createElement('li');li.append(action(`${project.name} · ${project.paused?'pausado':'activo'}`,()=>openProject(project.id)));return li;}));}
async function openProject(id){projectId=id;const snapshot=await api(`/projects/${id}`);$('project-name').textContent=snapshot.project.name;$('budget').textContent=`Tokens: ${snapshot.project.consumed} consumidos · ${snapshot.project.reserved} reservados · límite ${snapshot.project.token_limit}`;$('controls').hidden=false;$('tasks').replaceChildren(...snapshot.tasks.map(task=>{const div=document.createElement('div');div.className='task';const title=document.createElement('h3');title.textContent=`${task.key} · ${task.role}`;const state=document.createElement('p');state.className='state';state.textContent=task.status;div.append(title,state,action('Ver intentos y entregas',()=>detail(task.id,div)));if(task.status==='waiting_input')div.append(action('Responder pregunta',async()=>{const detail=await api(`/tasks/${task.id}`);const question=detail.messages.filter(m=>m.type==='question').at(-1)?.content??'Información necesaria';const content=prompt(question);if(!content)return;await api(`/tasks/${task.id}/input`,{version:task.version,content});await openProject(id);}));if(task.status==='reviewing'){div.append(action('Aceptar entrega',async()=>{const evidence=prompt('Evidencia de cumplimiento de los criterios:');if(!evidence)return;await api(`/tasks/${task.id}/review`,{version:task.version,decision:'accept',evidence});await openProject(id);}),action('Pedir corrección',async()=>{const defect=prompt('Defecto concreto a corregir:');if(!defect)return;await api(`/tasks/${task.id}/review`,{version:task.version,decision:'reject',evidence:defect,defects:[defect]});await openProject(id);}));}if(!['completed','cancelled'].includes(task.status))div.append(action('Cancelar tarea y descendientes',async()=>{await api(`/tasks/${task.id}/cancel`,{version:task.version});await openProject(id);}));if(['failed','needs_reconciliation','cancelled','blocked'].includes(task.status))div.append(action('Reintentar tras comprobar efectos',async()=>{const evidence=prompt('Describe cómo comprobaste los efectos del intento anterior:');if(!evidence)return;await api(`/tasks/${task.id}/retry`,{version:task.version,reconciled:true,evidence});await openProject(id);}));return div;}));const {events}=await api(`/events?projectId=${id}&cursor=0`);$('events').replaceChildren(...events.map(event=>{const li=document.createElement('li');li.textContent=`${new Date(event.occurred_at).toLocaleString()} · ${event.type} · ${event.task_id??'proyecto'}`;return li;}));}
async function detail(id,div){div.querySelector('.detail')?.remove();const result=await api(`/tasks/${id}`);const box=document.createElement('div');box.className='detail';for(const artifact of result.artifacts)box.append(action(`Descargar ${artifact.name}`,async()=>{const response=await fetch(`/api/v1/artifacts/${artifact.id}`,{headers:{Authorization:`Bearer ${token}`}});if(!response.ok)throw new Error('Descarga rechazada');const url=URL.createObjectURL(await response.blob());const link=document.createElement('a');link.href=url;link.download=artifact.name;link.click();setTimeout(()=>URL.revokeObjectURL(url),1000);}));for(const approval of result.approvals.filter(a=>a.status==='pending')){const pre=document.createElement('pre');pre.textContent=JSON.stringify(approval.action,null,2);box.append(pre,...['approved','denied'].map(decision=>action(decision==='approved'?'Aprobar acción exacta':'Denegar',async()=>{await api(`/approvals/${approval.id}/resolve`,{version:approval.version,actionHash:approval.action_hash,decision});await openProject(projectId);})));}const pre=document.createElement('pre');pre.textContent=JSON.stringify(result.attempts.map(({number,status,model,usage,usage_estimated,error})=>({number,status,model,usage,usage_estimated,error})),null,2);box.append(pre);div.append(box);}
$('login').onsubmit=async event=>{event.preventDefault();token=new FormData(event.target).get('token');try{await refresh();$('vps').hidden=!(await api('/capabilities')).features.vpsReport;$('auth').hidden=true;$('workspace').hidden=false;event.target.reset();status('Conectado.');if(!$('vps').hidden)startVpsReports();}catch(error){token='';status(error.message);}};
$('create').onsubmit=async event=>{event.preventDefault();const data=Object.fromEntries(new FormData(event.target));try{const result=await api('/requests',{...data,tokenLimit:Number(data.tokenLimit),source:'web',externalId:crypto.randomUUID()});await refresh();await openProject(result.projectId);event.target.reset();}catch(error){status(error.message);}};
$('plan').onsubmit=async event=>{event.preventDefault();try{if(!projectId)throw new Error('Selecciona un proyecto.');await api(`/projects/${projectId}/plans`,JSON.parse(new FormData(event.target).get('definition')));await openProject(projectId);status('Plan guardado.');}catch(error){status(error.message);}};
for(const cmd of ['pause','resume'])$(''+cmd).onclick=()=>api(`/projects/${projectId}/${cmd}`,{}).then(()=>openProject(projectId)).catch(error=>status(error.message));
$('refresh').onclick=()=>refresh().catch(error=>status(error.message));$('reload-project').onclick=()=>openProject(projectId).catch(error=>status(error.message));$('logout').onclick=()=>{token='';projectId=null;stopVpsReports();$('workspace').hidden=true;$('auth').hidden=false;$('projects').replaceChildren();$('tasks').replaceChildren();$('events').replaceChildren();status('Desconectado.');};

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
