<script lang="ts">
  import causeway from '../assets/img/nb-causeway.jpg'
  import everglades from '../assets/img/nb-everglades.jpg'
  import nightAvenue from '../assets/img/nb-night-avenue.jpg'
  import poster from '../assets/img/05-beach-poster.jpg'
  import logo from '../assets/logo/mandy-logo-full.svg'
  import beachLoop from '../assets/video/05-beach-loop.mp4'
  import type { Page } from './routes'

  let {
    page,
    animate,
    dim,
    introing,
  }: {
    page: Page
    /** Motion may run: the video plays on PLAY, else it is paused. */
    animate: boolean
    /** The game is playing: the video is dimmed. */
    dim: boolean
    /** The logo reveal: the scene is seen through the logo's shape, which grows. */
    introing: boolean
  } = $props()

  const STILLS: Record<Exclude<Page, 'play'>, string> = {
    benchmark: nightAvenue,
    setup: everglades,
    settings: causeway,
    // The beach still of PLAY's loop, standing still.
    mods: poster,
    console: nightAvenue,
  }

  let video = $state<HTMLVideoElement>()
  let videoSrc = $state(beachLoop)
  let usingBlob = $state(false)
  let videoFailed = $state(false)
  let reloading = $state(false)

  // WebKitGTK's custom `tauri://` / local asset handler does not answer HTTP Range requests for `<video>`.
  // Fetching the bundled asset into a `blob:` URL lets GStreamer seek and play it cleanly.
  $effect(() => {
    if (typeof fetch !== 'function' || typeof URL?.createObjectURL !== 'function') return
    let cancelled = false
    let objectUrl: string | null = null
    fetch(beachLoop)
      .then((res) => (res.ok ? res.blob() : null))
      .then((blob) => {
        if (cancelled || !blob) return
        objectUrl = URL.createObjectURL(blob)
        usingBlob = true
        videoFailed = false
        videoSrc = objectUrl
      })
      .catch(() => {})
    return () => {
      cancelled = true
      if (objectUrl) URL.revokeObjectURL(objectUrl)
    }
  })

  $effect(() => {
    void videoSrc
    if (!video) return
    if (animate && page === 'play') {
      if (usingBlob && video.currentTime > 0) {
        reloading = true
        video.load()
      }
      // Autoplay can be refused (the promise rejects); jsdom answers nothing at all.
      Promise.resolve(video.play()).catch(() => {})
    } else {
      video.pause()
    }
  })
</script>

<div class="world" class:introing style:--logo-url="url({logo})">
  <div class="scene">
    {#if page === 'play' && usingBlob}
      <div class="bgv backdrop" class:dim style:background-image="url({poster})"></div>
    {/if}
    <video
      bind:this={video}
      class="bgv"
      class:dim
      class:away={page !== 'play' || videoFailed}
      class:reloading
      src={videoSrc}
      poster={usingBlob ? undefined : poster}
      muted
      loop={!usingBlob}
      playsinline
      preload="auto"
      onloadeddata={() => {
        if (video && animate && page === 'play') {
          Promise.resolve(video.play()).catch(() => {})
        }
      }}
      onplaying={() => {
        reloading = false
      }}
      onended={() => {
        if (!video || !animate || page !== 'play') return
        reloading = true
        video.load()
        Promise.resolve(video.play()).catch(() => {})
      }}
      onerror={() => {
        reloading = false
        videoFailed = true
      }}
      aria-hidden="true"
    ></video>
    {#if page !== 'play'}
      <div class="still {page}" style:background-image="url({STILLS[page]})"></div>
    {:else if videoFailed}
      <div class="still play" style:background-image="url({poster})"></div>
    {/if}
  </div>
  <div class="shade" class:play={page === 'play'}></div>
</div>

<style>
  .world {
    position: absolute;
    inset: 0;
    overflow: hidden;
  }
  .scene {
    position: absolute;
    inset: 0;
    overflow: hidden;
    view-transition-name: scene;
  }
  .bgv,
  .still {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    object-fit: cover;
    filter: var(--scene-dim);
  }
  .bgv {
    object-position: 58% 50%;
    transition: filter var(--dur-video-filter) ease;
  }
  /* While the game runs the video goes darker still (--video-dim is darker than --scene-dim on both counts). */
  .bgv.dim {
    filter: var(--video-dim);
  }
  /* Motion off (a run starts, reduced motion, the window idle): the dim changes at once, no 900 ms fade. */
  :global(:root[data-motion='off']) .bgv {
    transition: none;
  }
  .bgv.away {
    display: none;
  }
  .bgv.reloading {
    opacity: 0;
  }
  .backdrop {
    background-size: cover;
    background-position: 58% 50%;
  }
  .still {
    background-size: cover;
    background-position: center;
    transform: scale(1.04);
  }
  .shade {
    position: absolute;
    inset: 0;
    pointer-events: none;
    view-transition-name: shade;
    background: var(--shade-page);
  }
  .shade.play {
    background: var(--shade-play);
  }

  /* The intro (INVENTORY 2.4): the world is cut out by the logo, which grows past the window; the scene settles. */
  .world.introing {
    z-index: 21;
    -webkit-mask: var(--logo-url) center / 360px no-repeat;
    mask: var(--logo-url) center / 360px no-repeat;
    animation: intro-reveal var(--dur-intro) var(--ease-io) forwards;
  }
  .world.introing .scene {
    animation: intro-settle var(--dur-intro-scene) var(--ease-out) forwards;
  }
  @keyframes intro-reveal {
    0%,
    28% {
      -webkit-mask-size: 360px;
      mask-size: 360px;
    }
    100% {
      -webkit-mask-size: 9000px;
      mask-size: 9000px;
    }
  }
  @keyframes intro-settle {
    0%,
    27% {
      transform: scale(1.45);
    }
    100% {
      transform: scale(1);
    }
  }
</style>
