import { render } from "solid-js/web";
import "./styles/tokens.css";
import "./styles/app.css";
import App from "./App";
import { initI18n, readyI18n } from "./lib/i18n";
import { applyPalette, applyTheme, resolveInitialPalette, resolveInitialTheme } from "./lib/theme";

applyTheme(resolveInitialTheme(), false);
applyPalette(resolveInitialPalette(), false);
initI18n();

async function mountApp() {
  await readyI18n();
  const root = document.getElementById("root");
  if (root) {
    render(() => <App />, root);
  }
}

void mountApp();
