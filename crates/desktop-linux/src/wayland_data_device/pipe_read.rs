//! 读对方给的内容（拖进来的、剪贴板里的）：管道可读时读一段，不阻塞线程，对方关掉管道就读完了。
//! 读的那头和写的那头可能都在这个线程上（拖到自己窗口里、读自己放的主选区），一口气读完会卡死。

use std::cell::RefCell;
use std::io::{ErrorKind, Read};
use std::rc::Rc;

use smithay_client_toolkit::data_device_manager::ReadPipe;
use smithay_client_toolkit::reexports::calloop::{LoopHandle, PostAction};

const CHUNK_BYTES: usize = 64 * 1024;

type Finished<State> = Box<dyn FnOnce(&mut State, Result<Vec<u8>, String>)>;

/// 把 `pipe` 读到对方关掉，交给 `finished`；超过 `limit` 字节就不读了，报错。
pub(super) fn read_to_end<State: 'static>(
    loop_handle: &LoopHandle<'static, State>,
    pipe: ReadPipe,
    limit: usize,
    finished: impl FnOnce(&mut State, Result<Vec<u8>, String>) + 'static,
) {
    // 注册失败时闭包拿不回来：结果经这个格子交出去。
    let slot: Rc<RefCell<Option<Finished<State>>>> =
        Rc::new(RefCell::new(Some(Box::new(finished))));
    let reader_slot = slot.clone();
    let mut data = Vec::new();
    let registered = loop_handle.insert_source(pipe, move |_, file, state| {
        // 只从里面读，不换掉也不关这个文件：它归事件源管。
        let file = unsafe { file.get_mut() };
        let mut chunk = [0; CHUNK_BYTES];
        let outcome = match file.read(&mut chunk) {
            Ok(0) => Ok(std::mem::take(&mut data)),
            Ok(count) if data.len() + count > limit => {
                Err(format!("it is larger than {} MB", limit / 1024 / 1024))
            }
            Ok(count) => {
                data.extend_from_slice(&chunk[..count]);
                return PostAction::Continue;
            }
            Err(error)
                if matches!(error.kind(), ErrorKind::Interrupted | ErrorKind::WouldBlock) =>
            {
                return PostAction::Continue;
            }
            Err(error) => Err(error.to_string()),
        };
        let finished = reader_slot.borrow_mut().take();
        if let Some(finished) = finished {
            finished(state, outcome);
        }
        PostAction::Remove
    });
    if let Err(error) = registered {
        let details = format!("could not wait for the data: {}", error.error);
        loop_handle.insert_idle(move |state| {
            let finished = slot.borrow_mut().take();
            if let Some(finished) = finished {
                finished(state, Err(details));
            }
        });
    }
}
