import { render } from "solid-js/web";
import App from "./App";
import "./styles.css";

if (import.meta.env.DEV && !("__TAURI_INTERNALS__" in window)) await (await import("./mock")).install();

render(() => <App />, document.getElementById("root")!);
