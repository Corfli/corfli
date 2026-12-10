// A game's page: the game (a Corfli program built for WebAssembly, drawn
// with the corgame module) runs on the page's canvas.
"use strict";
(function () {
  const canvas = document.getElementById("game"), note = document.getElementById("game-note");
  const name = canvas.dataset.game;
  document.getElementById("game-full").addEventListener("click", () => corfliFullscreen(canvas));
  fetch(name + ".wasm").then((r) => r.arrayBuffer()).then((bytes) => {
    note.textContent = "Click the game, then use the keys.";
    canvas.addEventListener("focus", () => { note.textContent = canvas.dataset.keys; });
    canvas.addEventListener("blur", () => { note.textContent = "Click the game to play on."; });
    return corfliPlay(new Uint8Array(bytes), canvas, (fd, text) => { if (fd === 2) note.textContent = text.trim(); });
  }).catch((e) => { note.textContent = "The game couldn't start: " + (e && e.message ? e.message : e); });
})();
