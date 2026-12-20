<p align="left">
    <a href="https://cae.tedneustaedter.com">
        <img src="images/cae-logo.png" alt="CAE Logo" width="400">
    </a>
</p>

# CAE — Continuous Autonomous Execution

Why did I build CAE? AI agents are supposed to just run and do what they're told.  I find after 45m - 3h, they just stop.  They say something like "here's where things are at, next thing is <whatever>, give me the okay and I'll continue".  Has nothing to do with context, nothing to do with anything, other than the AI just decided it was time to stop.  Very annoying when I'm not at my laptop, so I built CAE.  /cae-init creates a .cae folder inside your project, /cae-start tells the CAE container to monitor progress and keep the AI going when it wants to stop, and /cae-halt (immediately) or cae-stop (when done current task) shutdown the CAE.  It's not perfect, it has flaws, but it seems to be doing it's job.  

So far I've only published and OpenCode plugin for Windows because I primarily run stuff with Qwen4 on my strix-halo machine, but I'll probably build one for Github Copilot soon for my frontier models, so stay tuned.  

CAE is a lightweight, model-independent and client-independent execution controller for
autonomous AI agents, by Ted Neustaedter (Sooke Software).

- Website: https://cae.tedneustaedter.com
- Repository: https://github.com/boxcar-teddy/cae

## The problem

AI coding agents frequently stop after completing a task or section, even when more work
remains. Instructions in AGENTS.md alone cannot fix this: a model cannot start another
inference request after its execution has ended. CAE provides a real execution mechanism —
a controller that detects when an agent stops and automatically resumes eligible work,
while the user keeps start/stop/halt/switch control.

