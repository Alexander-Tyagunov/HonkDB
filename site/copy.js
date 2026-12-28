// Gives each example a button that copies it.

export function copyButtons(blocks) {
  for (const block of blocks) {
    const copy = document.createElement("button"), code = block.querySelector("code");
    copy.type = "button";
    copy.textContent = "Copy";
    // live.js can change a version in the code later.
    const name = () => copy.setAttribute("aria-label", `Copy: ${code.textContent.slice(0, 80)}`);
    name();
    copy.addEventListener("focus", name);
    copy.addEventListener("click", async () => {
      try {
        await navigator.clipboard.writeText(code.textContent);
        copy.textContent = "Copied";
      } catch {
        getSelection().selectAllChildren(code);
        copy.textContent = "Selected";
      }
      setTimeout(() => (copy.textContent = "Copy"), 1600);
    });
    block.append(copy);
  }
}
