if (window.isSecureContext && "serviceWorker" in navigator) {
  navigator.serviceWorker.register("/service-worker.js").catch((error) => {
    console.warn("No se pudo activar el aviso de desconexión de Orquestrator.", error);
  });
}
