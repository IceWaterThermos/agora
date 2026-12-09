import { defineConfig } from 'vite'
import react from '@vitejs/plugin-react'

// Tauri 앱이 ../web/dist 를 화면으로 싣는다. 개발 중에는 tauri dev 가 devUrl(포트 1420)로 이 서버를 연다.
export default defineConfig({
  base: '/',
  plugins: [react()],
  // Rust 컴파일 오류가 Vite 출력에 가려지지 않도록 화면을 지우지 않는다.
  clearScreen: false,
  build: {
    outDir: 'dist',
    emptyOutDir: true,
  },
  server: {
    port: 1420,
    strictPort: true,
  },
})
