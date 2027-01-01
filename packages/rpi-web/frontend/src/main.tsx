import React from "react";
import { createRoot } from "react-dom/client";
import App from "./App";
import { installTouchFocusReset } from "./touchFocus";
import { installTouchPressReset } from "./touchPress";
import "./styles.css";
import "./workbench.css";
import "./desktop.css";
import "./ui-slim.css";
import "./composer-refinement.css";
import "./login.css";
import "./markdown.css";
import "./conversation-timeline.css";
import "./history-window.css";
import "./transcript-activity.css";
import "./touchPress.css";
import "./motion.css";
installTouchFocusReset();
installTouchPressReset();
createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>,
);
