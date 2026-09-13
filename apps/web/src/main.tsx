import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "./diagnostics";
import { App } from "./app";

const root = document.getElementById("root");
if (root === null) throw new Error("missing #root");
document.body.style.margin = "0";
createRoot(root).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
