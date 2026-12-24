// Runs before the first paint. It decides between the moving scene and the still pictures.
{
  let choice = null;
  try {
    choice = localStorage.getItem("motion");
  } catch {
    // Without storage, the choice of the system counts.
  }
  const calm = matchMedia("(prefers-reduced-motion: reduce)").matches;
  const weak = navigator.connection?.saveData || navigator.deviceMemory < 4 || navigator.hardwareConcurrency < 4;
  const still = choice ? choice === "still" : calm || weak;
  document.documentElement.classList.add(still ? "still" : "moving", "script");
}
