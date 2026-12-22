const host = process.argv[2] ?? 'local';
const token = process.env.ORCHESTRATOR_TOKEN;
const base = new URL(process.env.ORCHESTRATOR_URL || 'http://127.0.0.1:3000');
if (!token) throw new Error('Falta ORCHESTRATOR_TOKEN.');
if (!/^[a-zA-Z0-9][a-zA-Z0-9_-]{0,62}$/.test(host)) throw new Error('Alias de VPS inválido.');
if (base.username || base.password || !['http:', 'https:'].includes(base.protocol) ||
    (base.protocol === 'http:' && !['localhost', '127.0.0.1', '[::1]'].includes(base.hostname))) {
  throw new Error('Usá una URL HTTPS o una dirección local HTTP sin credenciales en la URL.');
}

async function get(path) {
  const response = await fetch(new URL('/api/v1' + path, base), {
    headers: {Authorization: `Bearer ${token}`},
    redirect: 'error',
    signal: AbortSignal.timeout(10000)
  });
  if (!response.ok) {
    await response.body?.cancel();
    throw new Error(`${path} devolvió HTTP ${response.status}`);
  }
  return response.json();
}

try {
  const {features} = await get('/capabilities');
  if (!features.vpsReport || !features.vpsPatches) {
    throw new Error('El panel necesita los complementos de Compose para informes y acciones de VPS.');
  }
  const report = await get('/vps/report');
  if (report.stale) throw new Error('El informe de VPS está desactualizado. Volvé a generar el informe.');
  const entry = Object.hasOwn(report.hosts, host) ? report.hosts[host] : undefined;
  if (!entry?.result || entry.error || !Array.isArray(entry.result.pending)) {
    throw new Error(`El informe no tiene una revisión exitosa del VPS ${host}.`);
  }
  if (entry.policy !== 'manual') throw new Error(`El VPS ${host} requiere política manual para aprobar desde el panel.`);
  if (entry.result.manualUpdatesAllowed !== true) {
    throw new Error(`El informe no confirma la autorización local para parches en ${host}.`);
  }
  const {history} = await get('/vps/patches/history/' + encodeURIComponent(host));
  if (!Array.isArray(history?.jobs)) throw new Error('El agente no devolvió el historial de parches.');
  const last = history.jobs[0];
  if (last && ['simulating', 'applying', 'unknown'].includes(last.state)) {
    throw new Error(`La operación más reciente de ${host} requiere revisión. Estado ${last.state}.`);
  }
  console.log(`VPS ${host} disponible para el piloto. Informe de ${report.startedAt}.`);
  console.log(`Sistema ${entry.result.os}. Parches pendientes ${entry.result.pending.length}.`);
  if (entry.result.rebootRequired) console.log('Ubuntu informa un reinicio pendiente.');
  if (Object.values(report.feeds).some(feed => feed.error) || entry.result.advisoryStatus === 'unavailable') {
    console.log('Alguna fuente de avisos no estuvo disponible en la última revisión.');
  }
} catch (error) {
  console.error('Comprobación del piloto incompleta. ' + error.message);
  process.exitCode = 1;
}
