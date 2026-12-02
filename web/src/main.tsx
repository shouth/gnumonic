// SPDX-License-Identifier: Apache-2.0

import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import { baked, served } from "./db/api";
import { ServeApp } from "./serve/App";
import "./styles.css";

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    {served() || baked() ? <ServeApp /> : <App />}
  </StrictMode>,
);
