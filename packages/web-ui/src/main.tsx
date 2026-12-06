import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "./index.css";
import { App } from "./App";
import { OverlayView } from "./OverlayView";

const params = new URLSearchParams(window.location.search);
const isOverlay = params.get("view") === "overlay";

createRoot(document.getElementById("root")!).render(
  <StrictMode>{isOverlay ? <OverlayView /> : <App />}</StrictMode>
);
