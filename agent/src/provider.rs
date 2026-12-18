use super::*;
use std::{path::PathBuf, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdout, Command},
    sync::Mutex,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Provider {
    #[default]
    Fedora,
    Ollama,
    Guided,
}
impl Provider {
    pub fn title(self) -> &'static str {
        match self {
            Self::Fedora => "DeepSeek 14B · Fedora",
            Self::Ollama => "Ollama · local",
            Self::Guided => "Guided · no AI",
        }
    }
    pub fn detail(self) -> String {
        match self {
            Self::Fedora => "Local PEFT · NF4 · adapter 6ea3d4f6".into(),
            Self::Ollama => format!("{} · loopback · identity unverified", tag()),
            Self::Guided => "Built-in command matching. No model calls.".into(),
        }
    }
}
fn tag() -> String {
    std::env::var("PCB_OLLAMA_MODEL").unwrap_or_else(|_| "deepseek-r1:14b".into())
}
fn training_root() -> PathBuf {
    std::env::var_os("PCB_TRAINING_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../PCB_LLM_TRAINING_ENGINE")
        })
}

struct Worker {
    child: Child,
    stdout: BufReader<ChildStdout>,
}
impl Worker {
    fn spawn() -> Result<Self> {
        let root = training_root()
            .canonicalize()
            .context("Missing training workspace. Set PCB_TRAINING_ROOT.")?;
        let exe = root.join(if cfg!(windows) {
            ".venv/Scripts/python.exe"
        } else {
            ".venv/bin/python"
        });
        ensure!(
            exe.is_file(),
            "Missing training Python environment under PCB_TRAINING_ROOT"
        );
        let mut child = Command::new(exe)
            .args(["-I", "-B", "-u", "-c", include_str!("local.py")])
            .arg(root)
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let stdout = BufReader::new(child.stdout.take().unwrap());
        Ok(Self { child, stdout })
    }
    async fn choose(&mut self, request: &Value, events: &Sender<Event>) -> Result<Value> {
        let line = format!("{request}\n");
        self.child
            .stdin
            .as_mut()
            .unwrap()
            .write_all(line.as_bytes())
            .await?;
        loop {
            let mut line = String::new();
            let n = (&mut self.stdout).take(16384).read_line(&mut line).await?;
            ensure!(
                n > 0 && n < 16384,
                "Local worker exited or returned invalid data. Check CUDA and the training environment."
            );
            let message: Value = serde_json::from_str(&line)?;
            if let Some(error) = message["error"].as_str() {
                bail!("{error}")
            }
            if let Some(status) = message["status"].as_str() {
                events.send(Event::Progress(status.into())).await?;
            } else {
                return Ok(message);
            }
        }
    }
}

// No redirects, proxy, shell expansion, model pulls, or user-supplied URLs.
async fn ollama_post(endpoint: &str, body: &Value) -> Result<Value> {
    let mut child = Command::new("curl")
        .args([
            "-q",
            "--silent",
            "--show-error",
            "--noproxy",
            "*",
            "--connect-timeout",
            "2",
            "--max-time",
            "90",
            "--max-filesize",
            "65536",
            "-H",
            "Content-Type: application/json",
            "--data-binary",
            "@-",
            &format!("http://127.0.0.1:11434/api/{endpoint}"),
        ])
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("Ollama transport requires curl")?;
    child
        .stdin
        .take()
        .unwrap()
        .write_all(body.to_string().as_bytes())
        .await?;
    let output = child.wait_with_output().await?;
    ensure!(
        output.status.success(),
        "Ollama unavailable at 127.0.0.1:11434. {}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    let v: Value = serde_json::from_slice(&output.stdout)?;
    if let Some(error) = v["error"].as_str() {
        bail!("Ollama: {error}")
    }
    Ok(v)
}

async fn ollama(request: &Value) -> Result<Value> {
    let model = tag();
    ensure!(
        !model.ends_with(":cloud") && !model.ends_with("-cloud"),
        "Cloud models are disabled"
    );
    let details = ollama_post("show", &json!({"model":model})).await?;
    ensure!(
        details["remote_host"].is_null()
            && details["remote_model"].is_null()
            && details["details"]["format"] == "gguf"
            && details["model_info"].is_object(),
        "Ollama requires an installed local GGUF model"
    );
    let choices = request["choices"].as_array().context("Missing actions")?;
    ensure!((2..=8).contains(&choices.len()), "Invalid action count");
    let letters: Vec<_> = ("ABCDEFGH").chars().take(choices.len()).collect();
    let options = letters
        .iter()
        .zip(choices)
        .map(|(letter, choice)| format!("{letter}. {choice}"))
        .collect::<Vec<_>>()
        .join("\n");
    let prompt = format!(
        "Choose the PCB Workbench action that best matches the request.\nRequest: {}\nAvailable actions:\n{options}\nReturn a JSON object with the letter of your choice.",
        request["prompt"]
    );
    let body = json!({
        "model": model, "prompt":prompt, "stream":false, "think":false,
        "options":{"temperature":0,"num_predict":32,"num_ctx":2048},
        "format":{"type":"object","properties":{"choice":{"type":"string","enum":letters}},
                  "required":["choice"],"additionalProperties":false}
    });
    let v = ollama_post("generate", &body).await?;
    ensure!(
        v["done"] == true && v["model"] == model,
        "Incomplete response or wrong Ollama tag"
    );
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Choice {
        choice: char,
    }
    let reply: Choice =
        serde_json::from_str(v["response"].as_str().context("Missing model output")?)?;
    let choice = letters
        .iter()
        .position(|letter| *letter == reply.choice)
        .context("Action unavailable")?;
    Ok(
        json!({"choice":choice,"identity":{"tag":model,"verified":false,"details":details["details"]},"input_tokens":v["prompt_eval_count"]}),
    )
}

#[derive(Clone, Default)]
pub struct Models(Arc<Mutex<Option<Worker>>>);
impl Models {
    pub async fn unload(&self) {
        self.0.lock().await.take();
    }
    pub async fn decide(
        &self,
        provider: Provider,
        prompt: &str,
        choices: &[String],
        guided: usize,
        events: &Sender<Event>,
        cancel: &Cancel,
    ) -> Result<Value> {
        let mut session = self.0.lock().await;
        cancel.check()?;
        let request = json!({"prompt":prompt,"choices":choices});
        let generate = async {
            match provider {
                Provider::Fedora => {
                    if session.is_none() {
                        *session = Some(Worker::spawn()?)
                    }
                    session.as_mut().unwrap().choose(&request, events).await
                }
                Provider::Ollama => {
                    session.take();
                    ollama(&request).await
                }
                Provider::Guided => Ok(json!({"choice":guided,"identity":"Guided · no model"})),
            }
        };
        let result = tokio::select! {
            r=generate=>r,
            _=tokio::time::sleep(Duration::from_secs(120))=>Err(anyhow::anyhow!("Model timed out after 120 s")),
            _=async{while !cancel.stopped(){tokio::time::sleep(Duration::from_millis(40)).await}}=>Err(anyhow::anyhow!("cancelled: model stopped"))
        };
        if result.is_err() {
            session.take();
        }
        result
    }
}
