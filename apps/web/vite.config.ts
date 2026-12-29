import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

// https://vitejs.dev/config/
export default defineConfig({
  plugins: [react()],
  // The linked SDKs also install React for their own tests.
  resolve: { dedupe: ["react", "react-dom"] },
  server: {
    port: 3000,
  },
});
