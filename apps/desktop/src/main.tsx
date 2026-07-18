import "@fontsource-variable/instrument-sans";
import "@fontsource/ibm-plex-mono/400.css";
import "@fontsource/ibm-plex-mono/500.css";
import "./styles/tokens.css";
import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import { attachEventStream } from "./lib/client";

// Subscribe once to the daemon's Tauri event streams for the app's lifetime.
void attachEventStream();

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>,
);
