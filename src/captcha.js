(() => {
  if (window.__glacierInstalled) return;
  window.__glacierInstalled = true;
  const send = (m) => { window.__glacierCaptcha = m; };
  const dress = () => {
    document.title = "Glacier | sign-in check";
    const style = document.createElement("style");
    style.textContent = `
      html::after { content: "Waiting for the server's sign-in check…"; position: fixed; inset: 0;
        display: flex; align-items: center; justify-content: center; background: #0b2545;
        color: #e8f7fc; font: 16px sans-serif; z-index: 2147483646; }
      #turnstile-widget { position: fixed; left: 50%; top: 62%; transform: translateX(-50%);
        z-index: 2147483647; }
      ruffle-player, ruffle-embed, ruffle-object { display: none !important; }`;
    document.head.appendChild(style);
  };
  if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", dress);
  else dress();
  let asked = false;
  const started = Date.now();
  const tick = setInterval(() => {
    if (window.captchaToken) {
      clearInterval(tick);
      send("token:" + window.captchaToken);
    } else if (!asked && window.turnstile && typeof window.triggerCaptcha === "function") {
      asked = true;
      window.triggerCaptcha();
    } else if (Date.now() - started > 90000) {
      clearInterval(tick);
      send("error:timed out");
    }
  }, 250);
})();
