// SAMPLES comes from samples.js: for each voice, the words with their times, and the waveform.
const audio = new Audio();
let current = null;

for (const element of document.querySelectorAll("[data-text]")) {
  element.replaceChildren(
    ...SAMPLES[element.dataset.text].words.map(([text, start, end]) => {
      if (start === undefined) return text;
      const word = document.createElement("span");
      word.textContent = text;
      word.dataset.start = start;
      word.dataset.end = end;
      return word;
    }),
  );
}

for (const bars of document.querySelectorAll(".bars")) {
  const heights = SAMPLES[bars.parentElement.dataset.play].bars;
  const loudest = Math.max(...heights);
  bars.replaceChildren(
    ...heights.map((height) => {
      const bar = document.createElement("i");
      bar.style.height = `${(height / loudest) * 100}%`;
      return bar;
    }),
  );
}

function show(time) {
  for (const word of current.text.querySelectorAll("span")) {
    word.classList.toggle("said", time >= word.dataset.start);
    word.classList.toggle("now", time >= word.dataset.start && time < word.dataset.end);
  }
  const bars = current.button.querySelectorAll(".bars i");
  bars.forEach((bar, i) => bar.classList.toggle("said", time >= (i / bars.length) * current.seconds));
}

function stop() {
  if (!current) return;
  audio.pause();
  show(-1);
  current.button.classList.remove("playing");
  current.text.classList.remove("playing");
  current = null;
}

function follow() {
  if (!current) return;
  show(audio.currentTime);
  requestAnimationFrame(follow);
}

for (const button of document.querySelectorAll("[data-play]")) {
  button.addEventListener("click", () => {
    const again = current?.button === button;
    stop();
    if (again) return;
    const key = button.dataset.play;
    current = { button, text: document.querySelector(`[data-text="${key}"]`), seconds: SAMPLES[key].seconds };
    button.classList.add("playing");
    current.text.classList.add("playing");
    audio.src = `audio/${key}.wav`;
    // Rejected when another sample is started before this one has loaded.
    audio.play().catch((error) => error.name !== "AbortError" && stop());
    follow();
  });
}
audio.addEventListener("ended", stop);
audio.addEventListener("error", stop);

const copy = document.getElementById("copy");
const copied = document.getElementById("copied");
let reset;
copy.addEventListener("click", async () => {
  const command = document.querySelector(".command code");
  if (navigator.clipboard) {
    await navigator.clipboard.writeText(command.textContent);
  } else {
    // Browsers offer the clipboard only over https and on localhost. This older way works elsewhere.
    getSelection().selectAllChildren(command);
    const worked = document.execCommand("copy");
    if (!worked) return; // The command stays selected, to copy by hand.
    getSelection().removeAllRanges();
  }
  copy.classList.add("done");
  copied.textContent = "Copied";
  clearTimeout(reset);
  reset = setTimeout(() => {
    copy.classList.remove("done");
    copied.textContent = "";
  }, 2000);
});
