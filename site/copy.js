// Gives each example a button that copies it.

export function copyButtons(blocks) {
  for (const block of blocks) {
    const copy = document.createElement("button"), code = block.querySelector("code");
    copy.type = "button";
    copy.textContent = "Copy";
    copy.setAttribute("aria-label", `Copy: ${code.textContent.slice(0, 80)}`);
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
