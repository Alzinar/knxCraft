"use strict";
const search = document.getElementById("search");
const view = document.getElementById("view");
const devices = [...document.querySelectorAll(".device")].map((element) => {
  const lower = (part) => part.textContent.toLowerCase();
  return {
    element,
    text: lower(element.querySelector("summary")) + " " + lower(element.querySelector(".facts")),
    changed: element.querySelector(".facts .c") !== null,
    // The page a parameter is on belongs to its text, so it can be searched too.
    tables: [...element.querySelectorAll(".list")].map((table) => ({
      // Heading, table and the explanation that can follow it.
      parts: [table.previousElementSibling, table, table.nextElementSibling].filter(Boolean),
      bodies: [...table.tBodies].map((body) => {
        const page = body.querySelector(".page");
        const text = page ? lower(page) + " " : "";
        const rows = [...body.rows].filter((row) => row !== page);
        return { element: body, rows: rows.map((row) => ({ row, text: text + lower(row) })) };
      }),
    })),
  };
});

function apply() {
  const words = search.value.toLowerCase().split(/\s+/).filter(Boolean);
  const wanted = view.value;
  const filtering = words.length > 0 || wanted !== "";
  let any = false;
  for (const device of devices) {
    // Words that name the device need not appear in the row as well.
    const missing = words.filter((word) => !device.text.includes(word));
    let found = missing.length === 0 && (wanted === "" || (wanted === "c" && device.changed));
    for (const table of device.tables) {
      let inTable = false;
      for (const body of table.bodies) {
        let inBody = false;
        for (const { row, text } of body.rows) {
          const fits = (wanted === "" || row.classList.contains(wanted)) &&
            missing.every((word) => text.includes(word));
          row.hidden = !fits;
          inBody ||= fits;
        }
        body.element.hidden = !inBody;
        inTable ||= inBody;
      }
      for (const part of table.parts) part.hidden = !inTable;
      found ||= inTable;
    }
    device.element.hidden = !found;
    if (filtering && found) device.element.open = true;
    any ||= found;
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
    for (const { element } of devices) element.open = open;
  });
}
document.getElementById("controls").addEventListener("submit", (event) => event.preventDefault());

// A link from the overview opens the device, even if the filter hides it.
function follow() {
  const target = document.getElementById(location.hash.slice(1));
  if (!target || !target.classList.contains("device")) return;
  if (target.hidden) {
    search.value = "";
    view.value = "";
    apply();
  }
  target.open = true;
  target.scrollIntoView();
}
addEventListener("hashchange", follow);
for (const link of document.querySelectorAll("a[href^='#d']")) {
  link.addEventListener("click", () => setTimeout(follow));
}
document.getElementById("controls").hidden = false;
// Browsers can keep the entries when the page is loaded again.
apply();
follow();
