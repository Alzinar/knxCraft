"use strict";
const search = document.getElementById("search");
const view = document.getElementById("view");
const lower = (part) => part.textContent.toLowerCase();
const sections = [...document.querySelectorAll("section")].map((section) => ({
  section,
  entries: [...section.querySelectorAll(".device")].map((element) => ({
    element,
    title: lower(element.querySelector("summary")),
    rows: [...element.querySelectorAll("tbody tr")].map((row) => ({ row, text: lower(row) })),
  })),
}));

function apply() {
  const words = search.value.toLowerCase().split(/\s+/).filter(Boolean);
  const filtering = words.length > 0 || view.value !== "";
  let any = !filtering;
  for (const { section, entries } of sections) {
    let inSection = !filtering;
    for (const { element, title, rows } of entries) {
      const fits = view.value === "" || element.dataset.state === view.value;
      // Words that name the entry need not appear in the row as well.
      const missing = words.filter((word) => !title.includes(word));
      let found = missing.length === 0;
      for (const { row, text } of rows) {
        row.hidden = !missing.every((word) => text.includes(word));
        found ||= !row.hidden;
      }
      element.hidden = !(fits && found);
      inSection ||= !element.hidden;
    }
    section.hidden = !inSection;
    any ||= inSection;
  }
  document.getElementById("nothing").hidden = any;
}

let timer;
search.addEventListener("input", () => {
  clearTimeout(timer);
  timer = setTimeout(apply, 150);
});
view.addEventListener("change", apply);
for (const [id, open] of [["open", true], ["close", false]]) {
  document.getElementById(id).addEventListener("click", () => {
    for (const { entries } of sections) for (const { element } of entries) element.open = open;
  });
}
document.getElementById("controls").addEventListener("submit", (event) => event.preventDefault());
document.getElementById("controls").hidden = false;
// Browsers can keep the entries when the page is loaded again.
apply();
