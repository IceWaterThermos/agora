import { defineConfig } from 'vite'
import react from '@vitejs/plugin-react'

// 개발 서버가 /api 를 넘겨 줄 agora web 백엔드 주소(agora web 의 기본 포트 7420).
const backend = 'http://127.0.0.1:7420'

export default defineConfig({
  base: '/',
  plugins: [react()],
  build: {
    outDir: 'dist',
    emptyOutDir: true,
  },
  server: {
    // 백엔드가 127.0.0.1 에 준 토큰 쿠키를 그대로 쓰려면 개발 서버도 127.0.0.1 에서 열어야 한다.
    host: '127.0.0.1',
    port: 5173,
    strictPort: true,
    proxy: {
      '/api': {
        target: backend,
        // Host 헤더를 대상 서버(127.0.0.1:7420)로 바꾼다. 백엔드의 Host 검사를 통과하기 위해서다.
        changeOrigin: true,
        // 백엔드는 쓰기 요청의 Origin 이 자기 주소인지 검사한다(CSRF 방지).
        // 개발 서버(5173)를 거친 요청은 Origin 을 백엔드 주소로 바꿔 넘긴다.
        headers: { origin: backend },
      },
    },
  },
})
