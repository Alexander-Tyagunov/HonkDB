import { call, forget, resume, signIn, signOut } from "./session.js";

const app = document.querySelector("#app");

/** Makes an element. A text always stays a text: nothing here reads HTML. */
function make(name, values = {}, ...children) {
  const element = Object.assign(document.createElement(name), values);
  element.append(...children);
  return element;
}

function showSignIn(message = "") {
  const name = make("input", { id: "name", autocomplete: "username", required: true });
  const password = make("input", {
    id: "password",
    type: "password",
    autocomplete: "current-password",
    required: true,
  });
  const error = make("p", { id: "error", role: "alert", textContent: message });
  const button = make("button", { textContent: "Sign in" });
  const form = make(
    "form",
    {},
    make("h1", { textContent: "LobsterDB" }),
    make("label", { htmlFor: "name", textContent: "Name" }),
    name,
    make("label", { htmlFor: "password", textContent: "Password" }),
    password,
    error,
    button,
  );
  form.addEventListener("submit", async (event) => {
    event.preventDefault();
    button.disabled = true;
    error.textContent = "";
    try {
      await signIn(name.value, password.value);
      await showHome();
    } catch (failure) {
      error.textContent = failure.message;
      button.disabled = false;
    } finally {
      password.value = "";
    }
  });
  app.replaceChildren(form);
  name.focus();
}

async function showHome() {
  const { name } = await call("/api/me");
  const button = make("button", { id: "sign-out", textContent: "Sign out" });
  button.addEventListener("click", async () => {
    await signOut();
    showSignIn();
  });
  app.replaceChildren(make("p", { id: "who", textContent: `Signed in as ${name}` }), button);
}

try {
  if (await resume()) {
    await showHome();
  } else {
    await forget();
    showSignIn();
  }
} catch (failure) {
  showSignIn(failure.message);
}
