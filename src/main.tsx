import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import { ignoreWindowMenuKeys } from "./window-menu-keys";
import "./styles.css";

ignoreWindowMenuKeys(window);

ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>,
);
