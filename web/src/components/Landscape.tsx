import { gsap } from 'gsap'
import { memo, useLayoutEffect, useRef } from 'react'

// A small cut-paper landscape. Keep the grain and the detailed layers still during the drift.
export const Landscape = memo(function Landscape() {
  const art = useRef<SVGSVGElement>(null)
  useLayoutEffect(() => {
    const motion = gsap.matchMedia()
    motion.add('(prefers-reduced-motion: no-preference)', () => {
      gsap.to('.sky-blob', { x: -9, y: 6, duration: 9, repeat: -1, yoyo: true, ease: 'sine.inOut' })
      gsap.to('.clouds', { x: 14, duration: 16, repeat: -1, yoyo: true, ease: 'sine.inOut' })
    }, art)
    return () => motion.revert()
  }, [])

  return (
    <svg ref={art} className="landscape pointer-events-none" viewBox="0 0 560 296" aria-hidden="true">
      <defs>
        <path id="valley" d="M75 189C73 128 129 78 210 68C293 57 336-6 429 33C501 63 529 155 485 212C447 262 386 248 298 268C193 292 78 270 75 189Z" />
        <clipPath id="cutout"><use href="#valley" /></clipPath>
        <linearGradient id="sky" x2="0" y2="1">
          <stop stopColor="var(--sky)" />
          <stop offset=".58" stopColor="var(--haze)" />
        </linearGradient>
        <linearGradient id="water" x2="0" y2="1">
          <stop stopColor="var(--glint)" />
          <stop offset="1" stopColor="var(--water)" />
        </linearGradient>
        <filter id="paper">
          <feTurbulence type="fractalNoise" baseFrequency=".76" numOctaves="3" stitchTiles="stitch" />
          <feColorMatrix type="saturate" values="0" />
        </filter>
        <g id="leaf">
          <path d="M0 0C-23-14-18-48 0-68C15-46 19-15 0 0Z" />
          <path d="M0 0Q-3-26 0-56" stroke="var(--glint)" opacity=".6" fill="none" />
        </g>
        <path id="fir" d="M0 0L-1-11L-10-9L-5-18L-9-16L-4-28L-7-26L-2-38L-5-36L0-54L5-36L2-38L7-27L4-28L9-17L5-19L10-9L1-11Z" />
        <path id="birds" d="M0 0Q6-1 10 5Q12-2 20-4M28 8Q32 7 35 11Q37 6 42 6M35-10Q39-11 42-8Q44-12 49-13" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" />
      </defs>

      <path className="sky-blob" fill="var(--halo)" d="M51 169C41 74 185 11 304 43C395 68 527 85 519 175C513 246 414 277 326 249C192 206 62 280 51 169Z" />
      <path fill="none" stroke="var(--ochre)" strokeWidth="1.2" d="M47 194C11 53 204 34 300 42C466 56 568 116 511 205C464 278 363 271 307 280" />
      <g clipPath="url(#cutout)">
        <use href="#valley" fill="url(#sky)" />
        <circle cx="364" cy="89" r="40" fill="var(--sun)" />
        <g className="clouds" fill="var(--glint)" opacity=".8">
          <path d="M122 110Q146 105 161 106C170 96 181 96 190 103Q201 103 213 110Z" />
          <path d="M367 96Q392 91 402 92C414 77 433 82 440 90Q453 89 467 96Z" />
          <path d="M283 78Q319 71 357 78Z" />
        </g>
        <use href="#birds" x="231" y="81" />
        <path fill="var(--ridge)" d="M60 144Q140 105 208 125L267 96Q278 90 288 102L336 135L386 115Q393 110 404 115L525 155V215H60Z" />
        <path fill="var(--hill)" d="M38 180L125 116Q140 103 157 110L188 122L225 101Q233 96 244 105L275 126L301 139Q323 157 395 171L394 186H35Z" />
        <path fill="var(--hill-light)" d="M48 135C168 105 236 159 313 173C385 122 443 137 528 86L506 206H48Z" />
        <path fill="var(--forest)" d="M542 120C460 134 449 154 405 155C376 155 349 168 327 178L548 184ZM61 144C177 122 211 167 285 177L47 184Z" />
        <path fill="url(#water)" d="M71 177H515V284H71Z" />
        <g stroke="var(--glint)" strokeLinecap="round" fill="none" strokeWidth="2">
          <path d="M311 186H369M340 191H388M304 200H343M265 207H319M338 217H357M278 228H327M228 252H269M292 259H321" />
        </g>
        <g fill="var(--pine)">
          <path d="M37 158C150 147 211 184 253 187Q278 191 249 193L58 201ZM546 154C445 159 437 185 392 189Q367 195 406 196L539 203Z" />
          <use href="#fir" transform="translate(156 177) scale(.93)" />
          <use href="#fir" transform="translate(174 180) scale(.65)" />
          <use href="#fir" transform="translate(197 184) scale(.41)" />
          <use href="#fir" transform="translate(445 181) scale(.8)" />
          <use href="#fir" transform="translate(428 186) scale(.52)" />
        </g>
        <path fill="var(--meadow)" d="M71 164Q177 165 262 204C342 240 194 220 206 285H55ZM526 195C438 178 424 212 367 218C299 225 379 257 279 285H526Z" />
        <g fill="var(--deep)">
          <use href="#fir" transform="translate(398 234) scale(1.27)" />
          <use href="#fir" transform="translate(419 231) scale(1.86)" />
          <use href="#fir" transform="translate(437 238) scale(1.25)" />
          <path d="M60 182C122 167 234 235 282 286H60ZM520 202C442 174 403 229 347 248C292 266 271 257 224 280H517Z" />
        </g>
        <path fill="none" stroke="var(--glint)" opacity=".6" d="M122 208Q203 214 259 277M121 215Q181 219 246 277M332 264Q436 234 473 201" />
        <path d="M0 0H560V296H0Z" filter="url(#paper)" opacity=".28" style={{ mixBlendMode: 'soft-light' }} />
      </g>

      <g fill="var(--sprig)">
        <path d="M177 273Q104 255 52 144M416 248Q491 217 507 90M474 195Q495 164 528 158" stroke="var(--sprig)" strokeWidth="2.5" strokeLinecap="round" fill="none" />
        <use href="#leaf" transform="translate(65 170) rotate(-25) scale(.88)" />
        <use href="#leaf" transform="translate(88 204) rotate(-73)" />
        <use href="#leaf" transform="translate(95 213) rotate(-7) scale(.87 1.15)" />
        <use href="#leaf" transform="translate(124 244) rotate(-81) scale(1.1)" />
        <use href="#leaf" transform="translate(136 251) rotate(-8) scale(.84)" />
        <use href="#leaf" transform="translate(504 109) rotate(18) scale(.86)" />
        <use href="#leaf" transform="translate(492 156) rotate(-21) scale(1.04)" />
        <use href="#leaf" transform="translate(496 141) rotate(49) scale(.91)" />
        <use href="#leaf" transform="translate(499 171) rotate(66) scale(.78)" />
        <use href="#leaf" transform="translate(477 187) rotate(-17) scale(.85)" />
        <use href="#leaf" transform="translate(454 219) rotate(68) scale(1.15)" />
        <use href="#leaf" transform="translate(422 245) rotate(92) scale(.96 1.2)" />
      </g>
      <g fill="var(--ochre)">
        <circle cx="77" cy="79" r="6" />
        <circle cx="97" cy="63" r="3" />
        <circle cx="475" cy="53" r="4.5" />
        <circle cx="534" cy="184" r="5" />
        <circle cx="47" cy="221" r="3.5" />
      </g>
    </svg>
  )
})
