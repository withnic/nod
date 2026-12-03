// nod frontend placeholder (the real UI arrives in Phase 4).
"use strict";

window.addEventListener("DOMContentLoaded", () => {
  const status = document.getElementById("status");
  if (status) {
    status.textContent = window.__TAURI__ ? "Ready." : "Tauri runtime not detected.";
  }
});
