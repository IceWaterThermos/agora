// Go CLI(agora)를 Tauri 사이드카 이름(binaries/agora-<host triple>[.exe])으로 빌드한다.
// host triple 은 desktop/ 에서 실행한 `rustc -vV` 로 읽어 rust-toolchain.toml 의 툴체인과 맞춘다.
// 출력은 반드시 desktop/binaries/ 아래다(저장소 루트의 agora.exe 는 건드리지 않는다).
import { execFileSync } from 'node:child_process'
import { mkdirSync } from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

const desktopDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..')
const repoRoot = path.resolve(desktopDir, '..')

const info = execFileSync('rustc', ['-vV'], { cwd: desktopDir, encoding: 'utf8' })
const match = info.match(/^host:\s*(\S+)\s*$/m)
if (!match) {
  console.error('rustc -vV 출력에서 host triple 을 찾지 못했습니다:\n' + info)
  process.exit(1)
}
const triple = match[1]
const ext = process.platform === 'win32' ? '.exe' : ''
const outDir = path.join(desktopDir, 'binaries')
mkdirSync(outDir, { recursive: true })
const out = path.join(outDir, `agora-${triple}${ext}`)

console.log(`go build -o ${out} (${repoRoot})`)
execFileSync('go', ['build', '-o', out, '.'], { cwd: repoRoot, stdio: 'inherit' })
